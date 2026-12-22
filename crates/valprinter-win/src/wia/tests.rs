//! Runs the scan against a scanner made of real COM objects in this process. It is as
//! strict as a driver may be: a value outside what it reports as valid is E_INVALIDARG.

use std::collections::BTreeMap;
use std::sync::Mutex;

use windows::Win32::Devices::ImageAcquisition::{
    IEnumWIA_FORMAT_INFO, IWiaPropertyStorage, IWiaPropertyStorage_Impl, IWiaTransfer_Impl,
    IWiaTransferCallback, WIA_ERROR_OFFLINE, WIA_PROP_LIST, WIA_PROP_RANGE,
    WIA_TRANSFER_MSG_END_OF_STREAM, WIA_TRANSFER_MSG_STATUS, WiaTransferParams,
};
use windows::Win32::Foundation::{E_ACCESSDENIED, E_INVALIDARG, E_NOTIMPL, FILETIME, S_OK};
use windows::Win32::System::Com::StructuredStorage::{
    CAL, IEnumSTATPROPSTG, PROPSPEC, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0,
    PROPVARIANT_0_0_0, STATPROPSETSTG,
};
use windows::Win32::System::Com::{CoTaskMemAlloc, IStream, STREAM_SEEK_SET};
use windows::Win32::System::Variant::{VARENUM, VT_CLSID, VT_I4, VT_VECTOR};
use windows::core::{GUID, OutRef, PCWSTR, PWSTR, Ref, Result, implement};

use valprinter_core::copy::ScanImage;
use valprinter_core::job::{ScanFormat, ScanSettings};
use valprinter_core::scan_file;

use super::props::Valid;
use super::*;

/// 8.5 × 11.69 inches, the 2335's glass.
const GLASS: (i32, i32) = (8500, 11690);
const RESOLUTIONS: [i32; 6] = [75, 100, 150, 200, 300, 600];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Behaviour {
    Normal,
    /// Refuses the data type and only scans in colour.
    ColorOnly,
    /// Refuses to select an area.
    WholeGlass,
    /// Sends a JPEG whatever format is asked for.
    Jpeg,
    Unplugged,
    Silent,
}

#[implement(IWiaPropertyStorage, IWiaTransfer)]
struct FakeFlatbed {
    behaviour: Behaviour,
    values: Mutex<BTreeMap<u32, i32>>,
}

impl FakeFlatbed {
    fn storage(behaviour: Behaviour) -> IWiaPropertyStorage {
        let values = BTreeMap::from([
            (WIA_IPA_DATATYPE, WIA_DATA_COLOR as i32),
            (WIA_IPS_XRES, 200),
            (WIA_IPS_YRES, 200),
            (WIA_IPS_XPOS, 0),
            (WIA_IPS_YPOS, 0),
            (WIA_IPS_XEXTENT, GLASS.0 * 200 / 1000),
            (WIA_IPS_YEXTENT, GLASS.1 * 200 / 1000),
        ]);
        Self {
            behaviour,
            values: Mutex::new(values),
        }
        .into()
    }

    fn value(&self, id: u32) -> i32 {
        self.values.lock().unwrap()[&id]
    }

    /// Flags and numbers as a driver reports them.
    fn valid(&self, id: u32) -> (u32, Vec<i32>) {
        let glass = |size: i32, res| size * self.value(res) / 1000;
        let range = |max| (WIA_PROP_RANGE, vec![0, 0, max, 1]);
        match id {
            WIA_IPS_XRES | WIA_IPS_YRES => (
                WIA_PROP_LIST,
                [&[RESOLUTIONS.len() as i32, 200], &RESOLUTIONS[..]].concat(),
            ),
            WIA_IPS_XPOS | WIA_IPS_XEXTENT => range(glass(GLASS.0, WIA_IPS_XRES)),
            WIA_IPS_YPOS | WIA_IPS_YEXTENT => range(glass(GLASS.1, WIA_IPS_YRES)),
            _ => (0, Vec::new()),
        }
    }

    /// The page: gray level by row and column, so a flip or a shifted row shows.
    fn page(&self) -> (usize, usize, impl Fn(usize, usize) -> [u8; 3]) {
        (
            self.value(WIA_IPS_XEXTENT) as usize,
            self.value(WIA_IPS_YEXTENT) as usize,
            |x, y| [(x % 251) as u8, (y % 241) as u8, 7],
        )
    }

    /// Bottom row first, in bands, with the height filled in last.
    fn send_bmp(&self, stream: &IStream) {
        let (width, height, pixel) = self.page();
        let gray = self.value(WIA_IPA_DATATYPE) == WIA_DATA_GRAYSCALE as i32;
        let mut header = b"BM".to_vec();
        let palette = if gray { 1024 } else { 0 };
        for v in [0, 0, 54 + palette, 40, width as u32, 0] {
            header.extend(v.to_le_bytes());
        }
        header.extend(1u16.to_le_bytes());
        header.extend(if gray { 8u16 } else { 24 }.to_le_bytes());
        header.extend([0; 24]);
        if gray {
            header.extend((0..=255u8).flat_map(|v| [v, v, v, 0]));
        }
        write(stream, &header);

        let mut body = Vec::new();
        for y in (0..height).rev() {
            for x in 0..width {
                let [r, g, b] = pixel(x, y);
                if gray {
                    body.push(g);
                } else {
                    body.extend([b, g, r]);
                }
            }
            body.resize(body.len().next_multiple_of(4), 0);
        }
        for band in body.chunks(64 * 1024) {
            write(stream, band);
        }
        unsafe { stream.Seek(22, STREAM_SEEK_SET, None) }.unwrap();
        write(stream, &(height as u32).to_le_bytes());
    }

    fn send_jpeg(&self, stream: &IStream) {
        let (width, height, pixel) = self.page();
        let pixels = Pixels {
            width: width as u32,
            height: height as u32,
            components: 3,
            data: (0..width * height)
                .flat_map(|i| pixel(i % width, i / width))
                .collect(),
        };
        write(stream, &jpeg::encode(&pixels, 100).unwrap());
    }
}

fn write(stream: &IStream, data: &[u8]) {
    let mut written = 0;
    unsafe { stream.Write(data.as_ptr().cast(), data.len() as u32, Some(&mut written)) }
        .ok()
        .unwrap();
    assert_eq!(written as usize, data.len());
}

/// A `VT_VECTOR | VT_I4` owned the way a driver's is.
fn vector(numbers: &[i32]) -> PROPVARIANT {
    let elements = unsafe { CoTaskMemAlloc(size_of_val(numbers)) }.cast::<i32>();
    unsafe { elements.copy_from_nonoverlapping(numbers.as_ptr(), numbers.len()) };
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VARENUM(VT_VECTOR.0 | VT_I4.0),
                Anonymous: PROPVARIANT_0_0_0 {
                    cal: CAL {
                        cElems: numbers.len() as u32,
                        pElems: elements,
                    },
                },
                ..Default::default()
            }),
        },
    }
}

impl IWiaPropertyStorage_Impl for FakeFlatbed_Impl {
    fn ReadMultiple(
        &self,
        count: u32,
        spec: *const PROPSPEC,
        value: *mut PROPVARIANT,
    ) -> Result<()> {
        assert_eq!(count, 1);
        let id = unsafe { (*spec).Anonymous.propid };
        unsafe { value.write(self.value(id).into()) };
        Ok(())
    }

    fn WriteMultiple(
        &self,
        count: u32,
        spec: *const PROPSPEC,
        value: *const PROPVARIANT,
        _first: u32,
    ) -> Result<()> {
        assert_eq!(count, 1);
        let (id, value) = unsafe { ((*spec).Anonymous.propid, &*value) };
        if id == WIA_IPA_FORMAT {
            assert_eq!(value.vt(), VT_CLSID);
            let format = unsafe { *value.Anonymous.Anonymous.Anonymous.puuid };
            assert_eq!(format, WiaImgFmt_BMP);
            return Ok(());
        }
        assert_eq!(value.vt(), VT_I4);
        let value = i32::try_from(value)?;
        let refused = match self.behaviour {
            Behaviour::ColorOnly => id == WIA_IPA_DATATYPE || id == WIA_IPS_CUR_INTENT,
            Behaviour::WholeGlass => id == WIA_IPS_XPOS,
            _ => false,
        };
        if refused {
            return Err(E_ACCESSDENIED.into());
        }
        let (flags, numbers) = self.valid(id);
        if Valid::new(flags, &numbers).closest(value) != value {
            return Err(E_INVALIDARG.into());
        }
        let mut values = self.values.lock().unwrap();
        // The areas are in pixels, so a new resolution resets them to the whole glass.
        match id {
            WIA_IPS_XRES => _ = values.insert(WIA_IPS_XEXTENT, GLASS.0 * value / 1000),
            WIA_IPS_YRES => _ = values.insert(WIA_IPS_YEXTENT, GLASS.1 * value / 1000),
            _ => {}
        }
        values.insert(id, value);
        Ok(())
    }

    fn GetPropertyAttributes(
        &self,
        count: u32,
        spec: *const PROPSPEC,
        flags: *mut u32,
        value: *mut PROPVARIANT,
    ) -> Result<()> {
        assert_eq!(count, 1);
        let (valid, numbers) = self.valid(unsafe { (*spec).Anonymous.propid });
        unsafe {
            flags.write(valid);
            value.write(vector(&numbers));
        }
        Ok(())
    }

    fn DeleteMultiple(&self, _: u32, _: *const PROPSPEC) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn ReadPropertyNames(&self, _: u32, _: *const u32, _: *mut PWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn WritePropertyNames(&self, _: u32, _: *const u32, _: *const PCWSTR) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn DeletePropertyNames(&self, _: u32, _: *const u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Enum(&self) -> Result<IEnumSTATPROPSTG> {
        Err(E_NOTIMPL.into())
    }
    fn SetTimes(&self, _: *const FILETIME, _: *const FILETIME, _: *const FILETIME) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetClass(&self, _: *const GUID) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Stat(&self, _: *mut STATPROPSETSTG) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCount(&self) -> Result<u32> {
        Err(E_NOTIMPL.into())
    }
    fn GetPropertyStream(&self, _: *mut GUID, _: OutRef<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn SetPropertyStream(&self, _: *mut GUID, _: Ref<IStream>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
}

impl IWiaTransfer_Impl for FakeFlatbed_Impl {
    fn Download(&self, _flags: i32, callback: Ref<IWiaTransferCallback>) -> Result<()> {
        let callback = callback.ok()?;
        let message = |message: u32, percent| {
            let params = WiaTransferParams {
                lMessage: message as i32,
                lPercentComplete: percent,
                ulTransferredBytes: 0,
                hrErrorStatus: S_OK,
            };
            unsafe { callback.TransferCallback(0, &params) }
        };
        if self.behaviour == Behaviour::Unplugged {
            return Err(WIA_ERROR_OFFLINE.into());
        }
        let name = BSTR::from("Flatbed");
        let stream = unsafe { callback.GetNextStream(0, &name, &name) }?;
        message(WIA_TRANSFER_MSG_STATUS, 50)?;
        match self.behaviour {
            Behaviour::Silent => {}
            Behaviour::Jpeg => self.send_jpeg(&stream),
            _ => self.send_bmp(&stream),
        }
        message(WIA_TRANSFER_MSG_END_OF_STREAM, 100)
    }

    fn Upload(&self, _: i32, _: Ref<IStream>, _: Ref<IWiaTransferCallback>) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Cancel(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn EnumWIA_FORMAT_INFO(&self) -> Result<IEnumWIA_FORMAT_INFO> {
        Err(E_NOTIMPL.into())
    }
}

fn scan(behaviour: Behaviour, settings: &ScanSettings) -> crate::Result<Scan> {
    let _com = Apartment::enter()?;
    acquire(&FakeFlatbed::storage(behaviour), settings)
}

fn at_100_dpi(color: ColorMode) -> ScanSettings {
    ScanSettings {
        dpi: 100,
        color,
        ..ScanSettings::default()
    }
}

#[test]
fn color_page_arrives_upright() {
    let scan = scan(Behaviour::Normal, &at_100_dpi(ColorMode::Color)).unwrap();
    assert_eq!(scan.dpi, 100);
    let page = &scan.pixels;
    // A4 at 100 dpi.
    assert_eq!((page.width, page.height, page.components), (827, 1169, 3));
    for (x, y) in [(0, 0), (826, 0), (400, 600), (0, 1168), (826, 1168)] {
        let at = (y * 827 + x) * 3;
        let expected = [(x % 251) as u8, (y % 241) as u8, 7];
        assert_eq!(page.data[at..at + 3], expected, "pixel {x},{y}");
    }
}

#[test]
fn scan_becomes_a_file_and_a_copy() {
    let scan = scan(Behaviour::Normal, &at_100_dpi(ColorMode::Color)).unwrap();
    let pdf = scan_file::encode_pixels(&scan.pixels, scan.dpi, ScanFormat::Pdf).unwrap();
    assert!(pdf.starts_with(b"%PDF"));
    let copy = ScanImage::from_pixels(scan.pixels, scan.dpi).unwrap();
    assert_eq!((copy.width, copy.dpi_x, copy.dpi_y), (827, 100, 100));
}

#[test]
fn gray_page_has_one_component() {
    for behaviour in [Behaviour::Normal, Behaviour::ColorOnly] {
        let scan = scan(behaviour, &at_100_dpi(ColorMode::Grayscale)).unwrap();
        assert_eq!(scan.pixels.components, 1);
        assert_eq!(scan.pixels.data.len(), 827 * 1169);
    }
}

#[test]
fn paper_longer_than_the_glass_is_cut_to_it() {
    let settings = ScanSettings {
        media: MediaSize::Legal,
        ..at_100_dpi(ColorMode::Color)
    };
    let scan = scan(Behaviour::Normal, &settings).unwrap();
    assert_eq!((scan.pixels.width, scan.pixels.height), (850, 1169));
}

#[test]
fn whole_glass_when_the_area_is_refused() {
    let scan = scan(Behaviour::WholeGlass, &at_100_dpi(ColorMode::Color)).unwrap();
    assert_eq!((scan.pixels.width, scan.pixels.height), (850, 1169));
}

#[test]
fn accepts_a_jpeg_instead_of_a_bmp() {
    let scan = scan(Behaviour::Jpeg, &at_100_dpi(ColorMode::Color)).unwrap();
    assert_eq!((scan.pixels.width, scan.pixels.height), (827, 1169));
}

#[test]
fn errors_name_the_step_and_the_code() {
    let error = |behaviour| {
        scan(behaviour, &at_100_dpi(ColorMode::Color))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        error(Behaviour::Unplugged),
        "scanner WIA: gagal memindai: Scanner offline. Cek kabel USB dan daya printer. (0x80210005)"
    );
    assert_eq!(
        error(Behaviour::Silent),
        "scanner WIA: scanner tidak mengirim gambar"
    );
    let unknown = failed("membuka scanner")(E_INVALIDARG.into()).to_string();
    assert!(unknown.starts_with("scanner WIA: gagal membuka scanner: "));
    assert!(unknown.ends_with("(0x80070057)"), "{unknown}");
}

#[test]
fn closest_valid_value() {
    let list = Valid::new(WIA_PROP_LIST, &[3, 75, 75, 300, 600]);
    assert_eq!(list, Valid::List(vec![75, 300, 600]));
    assert_eq!([100, 300, 1200].map(|v| list.closest(v)), [75, 300, 600]);

    let range = Valid::new(WIA_PROP_RANGE, &[1, 100, 100, 8]);
    assert_eq!([0, 50, 97, 500].map(|v| range.closest(v)), [1, 49, 97, 97]);

    // Nothing usable reported: the driver gets what was asked for.
    assert_eq!(Valid::new(WIA_PROP_RANGE, &[]).closest(300), 300);
    assert_eq!(Valid::new(WIA_PROP_LIST, &[0, 0]).closest(300), 300);
    assert_eq!(Valid::new(0, &[1, 2, 3, 4]).closest(300), 300);
}

#[test]
fn knows_the_deskjet_by_name_or_usb_ids() {
    let device = |name: &str, pnp_id: &str| Device {
        name: name.into(),
        id: String::new(),
        pnp_id: pnp_id.into(),
    };
    assert!(device("HP DeskJet 2300 series", "").is_deskjet());
    assert!(device("HP DJ 2300 series", "").is_deskjet());
    let path = r"\\?\usb#vid_03f0&pid_3654&mi_00#6&1a2b3c&0&0000#{6bdd1fc6}";
    assert!(device("HP Scan", path).is_deskjet());
    assert!(!device("HP Scan", "").is_deskjet());
    assert!(!device("HP DeskJet 2700 series", r"\\?\usb#vid_03f0&pid_0001").is_deskjet());
    assert!(!device("Canon LiDE 2300", "").is_deskjet());
}

/// No DeskJet here, but this really talks to the WIA service of the Windows it runs on.
#[test]
fn asks_the_real_wia_service() {
    match find_scanner() {
        Ok(answer) => println!("WIA answered: {answer:?}"),
        Err(err) => println!("WIA is not available: {err}"),
    }
}
