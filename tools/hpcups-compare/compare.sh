#!/usr/bin/env bash
# Checks ValPrinter's PCL3 GUI encoder against HPLIP's hpcups filter, byte for byte.
#
# For each case, the same pixels go two ways:
#   pcl3gui_dump (ValPrinter)              -> ours.pcl
#   mkraster (CUPS raster, HPLIP PPD) -> hpcups -> hpcups.pcl
# and everything after "@PJL ENTER LANGUAGE=PCL3GUI" must match.
#
# Needs hpcups and the DeskJet 2300 PPD source (Debian/Ubuntu: printer-driver-hpcups),
# ppdc (cups-ppdc), libcups headers (libcups2-dev), a C compiler, cargo and python3.
#
#   tools/hpcups-compare/compare.sh            # all cases
#   tools/hpcups-compare/compare.sh "a4 draft color noise 1"
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
hpcups=${HPCUPS:-/usr/lib/cups/filter/hpcups}
drv=${HPCUPS_DRV:-/usr/share/cups/drv/hpcups.drv}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# MEDIA QUALITY COLOR PATTERN PAGES
cases=(
  "a4 normal color testpage 2"
  "a4 draft grayscale testpage 1"
  "letter best color photo 1"
  "legal draft color edges 1"
  "f4 normal color mixed 2"
  "a4 draft color noise 1"
  "letter draft color blank 2"
  "f4 normal grayscale edges 1"
  "a4 normal color noise 1"
  "4r normal color photo 1"
  "4r best color mixed 1"
)
if [ $# -gt 0 ]; then cases=("$@"); fi

ppdc -z -d "$work" "$drv" 2>/dev/null
source="$work/hp-deskjet_2300_series.ppd.gz"
test -f "$source" || { echo "no DeskJet 2300 PPD in $drv" >&2; exit 1; }
# This PPD writes "/MediaType/cupsMediaType 5" where HPLIP's others have
# "/MediaType(Glossy)/cupsMediaType 5". libcups then drops the number, so hpcups would treat
# photo paper as plain. Without the empty key the printer gets what HP meant.
ppd="$work/deskjet_2300.ppd"
zcat "$source" | sed 's|<</MediaType/cupsMediaType|<</cupsMediaType|' >"$ppd"
cc -O2 -Wall -Wno-deprecated-declarations -o "$work/mkraster" "$here/mkraster.c" -lcups
cargo build --quiet --release --manifest-path "$root/Cargo.toml" -p valprinter-core --example pcl3gui_dump
dump="$root/target/release/examples/pcl3gui_dump"

failed=0
for case in "${cases[@]}"; do
  read -r media quality color pattern pages <<<"$case"
  case $media in a4) size=A4 ;; letter) size=Letter ;; legal) size=Legal ;; f4) size=8.5x13 ;; 4r) size=Photo4x6 ;; esac
  case $media in 4r) paper=Glossy ;; *) paper=Plain ;; esac
  case $quality in draft) mode=FastDraft ;; normal) mode=Normal ;; best) mode=Best ;; esac
  case $color in color) model=RGB ;; grayscale) model=KGray ;; esac

  # Pixels and raster stream through FIFOs: a 600 dpi page is 100 MB of RGB.
  rm -f "$work/rgb" "$work/ras"
  mkfifo "$work/rgb" "$work/ras"
  "$dump" "$media" "$quality" "$color" "$pattern" "$pages" "$work/rgb" "$work/ours.pcl" >"$work/ours.layout" &
  dump_pid=$!
  "$work/mkraster" "$ppd" "$size" "$paper" "$mode" "$model" "$work/rgb" "$pages" "$work/ras" >"$work/cups.layout" &
  raster_pid=$!
  PPD="$ppd" "$hpcups" 1 valprinter hpcups-compare 1 "" "$work/ras" >"$work/hpcups.pcl" 2>"$work/hpcups.log" &
  hpcups_pid=$!
  status=0
  wait $dump_pid || status=$?
  wait $raster_pid || status=$?
  wait $hpcups_pid || status=$?
  if [ $status -ne 0 ]; then
    echo "FAIL  $case: a tool failed (exit $status)"
    tail -5 "$work/hpcups.log" >&2 || true
    failed=1
    continue
  fi

  # Same printable area as libcups computes from the PPD?
  ours=$(grep -E '^(width|height)=' "$work/ours.layout" | tr '\n' ' ')
  theirs=$(grep -E '^(width|height)=' "$work/cups.layout" | tr '\n' ' ')
  if [ "$ours" != "$theirs" ]; then
    echo "FAIL  $case: layout $ours, libcups $theirs"
    failed=1
    continue
  fi

  if python3 "$here/compare.py" "$work/ours.pcl" "$work/hpcups.pcl" "$case"; then :; else failed=1; fi
done
exit $failed
