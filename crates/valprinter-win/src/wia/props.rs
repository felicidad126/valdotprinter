//! Typed access to a WIA item's properties, which WIA keeps in a COM property storage.

use windows::Win32::Devices::ImageAcquisition::{
    IWiaPropertyStorage, WIA_IPA_FIRST, WIA_LIST_VALUES, WIA_PROP_LIST, WIA_PROP_RANGE,
};
use windows::Win32::System::Com::StructuredStorage::{
    InitPropVariantFromCLSID, PROPSPEC, PROPSPEC_0, PROPVARIANT, PRSPEC_PROPID,
};
use windows::Win32::System::Variant::{VT_I4, VT_VECTOR};
use windows::core::{BSTR, GUID, Result};

pub struct Props<'a>(pub &'a IWiaPropertyStorage);

impl Props<'_> {
    pub fn number(&self, id: u32) -> Result<i32> {
        i32::try_from(&self.read(id)?)
    }

    pub fn string(&self, id: u32) -> Result<String> {
        Ok(String::from_utf16_lossy(&BSTR::try_from(&self.read(id)?)?))
    }

    pub fn set(&self, id: u32, value: i32) -> Result<()> {
        self.write(id, &value.into())
    }

    pub fn set_guid(&self, id: u32, value: &GUID) -> Result<()> {
        self.write(id, &unsafe { InitPropVariantFromCLSID(value) }?)
    }

    /// Writes the valid value closest to `wanted`. A value outside what the driver reports
    /// as valid is refused with "The parameter is incorrect".
    pub fn set_closest(&self, id: u32, wanted: i32) -> Result<()> {
        let valid = self.valid(id).unwrap_or(Valid::Any);
        let value = valid.closest(wanted);
        if value != wanted {
            log::info!("WIA property {id}: {wanted} becomes {value}, valid is {valid:?}");
        }
        self.set(id, value)
    }

    fn read(&self, id: u32) -> Result<PROPVARIANT> {
        let mut value = PROPVARIANT::default();
        unsafe { self.0.ReadMultiple(1, &spec(id), &mut value) }?;
        Ok(value)
    }

    fn write(&self, id: u32, value: &PROPVARIANT) -> Result<()> {
        unsafe { self.0.WriteMultiple(1, &spec(id), value, WIA_IPA_FIRST) }
    }

    fn valid(&self, id: u32) -> Result<Valid> {
        let (mut flags, mut value) = (0, PROPVARIANT::default());
        unsafe {
            self.0
                .GetPropertyAttributes(1, &spec(id), &mut flags, &mut value)
        }?;
        Ok(Valid::new(flags, numbers(&value)))
    }
}

fn spec(id: u32) -> PROPSPEC {
    PROPSPEC {
        ulKind: PRSPEC_PROPID,
        Anonymous: PROPSPEC_0 { propid: id },
    }
}

/// The elements of a `VT_VECTOR | VT_I4`, or nothing for any other type.
fn numbers(value: &PROPVARIANT) -> &[i32] {
    if value.vt().0 != VT_VECTOR.0 | VT_I4.0 {
        return &[];
    }
    let vector = unsafe { value.Anonymous.Anonymous.Anonymous.cal };
    if vector.pElems.is_null() {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(vector.pElems, vector.cElems as usize) }
}

/// The values a driver accepts for a property.
#[derive(Debug, PartialEq, Eq)]
pub enum Valid {
    Any,
    Range { min: i32, max: i32, step: i32 },
    List(Vec<i32>),
}

impl Valid {
    /// `numbers` is laid out as WIA_RANGE_* (min, nominal, max, step) or WIA_LIST_*
    /// (count, nominal, then the values).
    pub fn new(flags: u32, numbers: &[i32]) -> Self {
        if flags & WIA_PROP_RANGE != 0
            && let [min, _, max, step] = *numbers
            && min <= max
        {
            return Self::Range { min, max, step };
        }
        if flags & WIA_PROP_LIST != 0
            && let Some(values) = numbers.get(WIA_LIST_VALUES as usize..)
            && !values.is_empty()
        {
            return Self::List(values.to_vec());
        }
        Self::Any
    }

    pub fn closest(&self, wanted: i32) -> i32 {
        match self {
            Self::Any => wanted,
            Self::Range { min, max, step } => {
                let value = wanted.clamp(*min, *max);
                value - (value - min) % (*step).max(1)
            }
            Self::List(values) => values
                .iter()
                .copied()
                .min_by_key(|v| v.abs_diff(wanted))
                .unwrap_or(wanted),
        }
    }
}
