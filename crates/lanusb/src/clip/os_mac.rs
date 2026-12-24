//! Appunti del Mac attraverso `osascript` (macOS non avvisa quando
//! cambiano: si guarda il contatore quattro volte al secondo).

use super::{Cmd, Content, HTML, PNG, RTF, TEXT};
use std::io::BufRead;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const WATCH: &str = r#"
ObjC.import('AppKit');
function run(a) {
  const pb = $.NSPasteboard.generalPasteboard, dir = a[0], out = $.NSFileHandle.fileHandleWithStandardOutput;
  let last = pb.changeCount, k = 0;
  for (;;) {
    delay(0.25);
    if (pb.changeCount === last) continue;
    last = pb.changeCount;
    const types = ObjC.deepUnwrap(pb.types) || [], has = (t) => types.indexOf(t) >= 0;
    if (has('org.lanusb.clip') || has('org.nspasteboard.ConcealedType') || has('org.nspasteboard.TransientType')) continue;
    const r = { files: [], formats: [] }, items = pb.pasteboardItems;
    for (let i = 0; i < items.count; i++) {
      const u = ObjC.unwrap(items.objectAtIndex(i).stringForType('public.file-url'));
      if (u) r.files.push(ObjC.unwrap($.NSURL.URLWithString(u).path));
    }
    if (!r.files.length) {
      const text = has('public.utf8-plain-text');
      const save = (m, d) => { const p = dir + '/' + (++k); if (d.writeToFileAtomically(p, true)) r.formats.push([m, p]); };
      if (text) save('text/plain', pb.dataForType('public.utf8-plain-text'));
      if (has('public.html')) save('text/html', pb.dataForType('public.html'));
      if (has('public.rtf')) save('text/rtf', pb.dataForType('public.rtf'));
      if (!text && has('public.png')) save('image/png', pb.dataForType('public.png'));
      else if (!text && has('public.tiff')) save('image/png', $.NSBitmapImageRep.imageRepWithData(pb.dataForType('public.tiff')).representationUsingTypeProperties(4, $({})));
    }
    out.writeData($(JSON.stringify(r) + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
  }
}"#;

const SET: &str = r#"
ObjC.import('AppKit');
function run(a) {
  const r = JSON.parse(a[0]), pb = $.NSPasteboard.generalPasteboard;
  const uti = { 'text/plain': 'public.utf8-plain-text', 'text/html': 'public.html', 'text/rtf': 'public.rtf', 'image/png': 'public.png' };
  pb.clearContents;
  if (r.files.length) pb.writeObjects($(r.files.map((f) => $.NSURL.fileURLWithPath(f))));
  const own = ['org.lanusb.clip'].concat(r.formats.map((f) => uti[f[0]]));
  pb.addTypesOwner($(own), $());
  pb.setStringForType('1', 'org.lanusb.clip');
  r.formats.forEach((f) => pb.setDataForType($.NSData.dataWithContentsOfFile(f[1]), uti[f[0]]));
}"#;

pub fn run(rx: std::sync::mpsc::Receiver<Cmd>, images: bool, mut copied: impl FnMut(Content)) -> Result<(), String> {
    let dir = super::spool().join("mac");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut child = Command::new("osascript").args(["-l", "JavaScript", "-e", WATCH]).arg(&dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| format!("osascript: {e}"))?;
    let out = child.stdout.take().ok_or("osascript")?;
    let child = std::sync::Arc::new(std::sync::Mutex::new(child));
    let (c2, d2) = (child.clone(), dir.clone());
    std::thread::spawn(move || {
        for c in rx {
            match c {
                Cmd::Set(c) => {
                    let mut formats = Vec::new();
                    for (i, (m, b)) in c.formats.iter().filter(|f| [TEXT, HTML, RTF, PNG].contains(&f.0.as_str())).enumerate() {
                        let p = d2.join(format!("a{i}"));
                        if std::fs::write(&p, b).is_ok() {
                            formats.push((m.clone(), p));
                        }
                    }
                    let j = serde_json::json!({ "files": c.files, "formats": formats }).to_string();
                    let ok = Command::new("osascript").args(["-l", "JavaScript", "-e", SET, &j]).stdout(Stdio::null()).stderr(Stdio::null()).status();
                    if !ok.is_ok_and(|s| s.success()) {
                        tracing::warn!("appunti condivisi: osascript non riesce a scrivere gli appunti");
                    }
                    formats.iter().for_each(|f| drop(std::fs::remove_file(&f.1)));
                }
                Cmd::Stop => break,
            }
        }
        let _ = super::lock_child(&c2).kill();
    });
    #[derive(serde::Deserialize)]
    struct Line {
        files: Vec<PathBuf>,
        formats: Vec<(String, PathBuf)>,
    }
    for l in std::io::BufReader::new(out).lines().map_while(Result::ok) {
        let Ok(l) = serde_json::from_str::<Line>(&l) else { continue };
        let formats = l
            .formats
            .into_iter()
            .filter_map(|(m, p)| {
                let b = std::fs::read(&p).ok();
                let _ = std::fs::remove_file(&p);
                b.map(|b| (m, b))
            })
            .filter(|f| images || f.0 != PNG)
            .collect();
        copied(Content { formats, files: l.files });
    }
    let _ = super::lock_child(&child).wait();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
