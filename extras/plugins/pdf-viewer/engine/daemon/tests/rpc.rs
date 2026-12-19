use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

struct Daemon {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
    events: Vec<Value>,
    early: std::collections::HashMap<u64, Value>,
    next: u64,
}

impl Daemon {
    fn spawn(cache: &Path) -> Daemon {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ardia-darkline"))
            .arg("--cache-dir")
            .arg(cache)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn ardia-darkline");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                let v: Value = serde_json::from_str(&line)
                    .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line}"));
                if tx.send(v).is_err() {
                    break;
                }
            }
        });
        Daemon {
            child,
            stdin,
            lines: rx,
            events: Vec::new(),
            early: std::collections::HashMap::new(),
            next: 1,
        }
    }

    fn send(&mut self, method: &str, params: Value) -> u64 {
        let id = self.next;
        self.next += 1;
        let line = serde_json::to_string(&json!({ "id": id, "method": method, "params": params }))
            .unwrap();
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
        id
    }

    fn wait(&mut self, id: u64) -> Value {
        if let Some(v) = self.early.remove(&id) {
            return v;
        }
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) if v.get("event").is_some() => self.events.push(v),
                Ok(v) if v.get("id").and_then(Value::as_u64) == Some(id) => return v,
                Ok(v) => match v.get("id").and_then(Value::as_u64) {
                    Some(other) if other < self.next => {
                        self.early.insert(other, v);
                    }
                    _ => panic!("unexpected line {v}"),
                },
                Err(RecvTimeoutError::Timeout) => panic!("no reply to request {id}"),
                Err(RecvTimeoutError::Disconnected) => panic!("daemon exited"),
            }
        }
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let reply = self.wait(id);
        if let Some(e) = reply.get("error") {
            panic!("{method} failed: {e}");
        }
        reply["result"].clone()
    }

    fn call_err(&mut self, method: &str, params: Value) -> Value {
        let id = self.send(method, params);
        let reply = self.wait(id);
        reply
            .get("error")
            .cloned()
            .unwrap_or_else(|| panic!("{method} should fail, got {reply}"))
    }

    fn event_until(&mut self, mut done: impl FnMut(&[Value]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !done(&self.events) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) if v.get("event").is_some() => self.events.push(v),
                Ok(v) => panic!("unexpected reply {v}"),
                Err(_) => panic!(
                    "timed out waiting for events; have {} events",
                    self.events.len()
                ),
            }
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("ardia-darkline-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
}

fn sample_pdf() -> Vec<u8> {
    let pages: [(&str, &[&str]); 3] = [
        (
            "Introduction",
            &[
                "Ardia reads documents quickly.",
                "The darkline engine renders every page.",
                "Search finds the word zebra here.",
            ],
        ),
        (
            "Methods",
            &[
                "Tiles are drawn in parallel.",
                "Each tile is encoded as a bitmap.",
                "Another zebra appears on page two.",
            ],
        ),
        (
            "Results",
            &[
                "Editing previews without saving.",
                "Undo and redo rebuild the history.",
                "The final zebra closes the document.",
            ],
        ),
    ];
    let mut objs: Vec<String> = Vec::new();
    let n = pages.len();
    let font = 3 + n * 2;
    let outline = font + 1;
    let first_item = outline + 1;
    let link = first_item + n;
    objs.push(
        "<< /Type /Catalog /Pages 2 0 R /Outlines OUTLINE 0 R /PageMode /UseOutlines >>"
            .replace("OUTLINE", &outline.to_string()),
    );
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 3 + i * 2)).collect();
    objs.push(format!(
        "<< /Type /Pages /Kids [{}] /Count {n} >>",
        kids.join(" ")
    ));
    for (i, (title, lines)) in pages.iter().enumerate() {
        let annots = if i == 0 {
            format!(" /Annots [{link} 0 R]")
        } else {
            String::new()
        };
        objs.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 {font} 0 R >> >> /Contents {} 0 R{annots} >>", 4 + i * 2));
        let mut content = format!("BT /F1 28 Tf 72 700 Td ({}) Tj ET\n", escape(title));
        for (k, l) in lines.iter().enumerate() {
            content.push_str(&format!(
                "BT /F1 14 Tf 72 {} Td ({}) Tj ET\n",
                640 - k as i32 * 28,
                escape(l)
            ));
        }
        content.push_str("0.2 0.4 0.8 rg 72 300 200 120 re f\n");
        objs.push(format!(
            "<< /Length {} >>\nstream\n{content}endstream",
            content.len()
        ));
    }
    objs.push(
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
            .to_string(),
    );
    objs.push(format!(
        "<< /Type /Outlines /First {first_item} 0 R /Last {} 0 R /Count {n} >>",
        first_item + n - 1
    ));
    for (i, (title, _)) in pages.iter().enumerate() {
        let prev = if i > 0 {
            format!(" /Prev {} 0 R", first_item + i - 1)
        } else {
            String::new()
        };
        let next = if i + 1 < n {
            format!(" /Next {} 0 R", first_item + i + 1)
        } else {
            String::new()
        };
        objs.push(format!(
            "<< /Title ({title}) /Parent {outline} 0 R /Dest [{} 0 R /XYZ 0 792 0]{prev}{next} >>",
            3 + i * 2
        ));
    }
    objs.push("<< /Type /Annot /Subtype /Link /Rect [72 600 400 620] /Border [0 0 0] /A << /S /GoTo /D [5 0 R /XYZ 0 792 0] >> >>".to_string());
    let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objs.len() + 1).as_bytes());
    for o in offsets {
        out.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
    }
    out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R /Info << /Title (Darkline Sample) /Author (Ardia) >> >>\nstartxref\n{xref}\n%%EOF\n", objs.len() + 1).as_bytes());
    out
}

fn check_bmp(path: &str, w: u64, h: u64) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    assert_eq!(&bytes[..2], b"BM", "{path} is not a BMP");
    let size = u32::from_le_bytes(bytes[2..6].try_into().unwrap()) as usize;
    assert_eq!(size, bytes.len());
    let bw = i32::from_le_bytes(bytes[18..22].try_into().unwrap());
    let bh = i32::from_le_bytes(bytes[22..26].try_into().unwrap());
    let bpp = u16::from_le_bytes(bytes[28..30].try_into().unwrap());
    assert_eq!(bw as u64, w);
    assert_eq!((-bh) as u64, h);
    assert_eq!(bpp, 24);
    let row = (w as usize * 3).div_ceil(4) * 4;
    assert_eq!(bytes.len(), 54 + row * h as usize);
}

fn tile_events(events: &[Value], generation: u64) -> Vec<&Value> {
    events
        .iter()
        .filter(|e| e["event"] == "tile" && e["params"]["generation"] == generation)
        .collect()
}

#[test]
fn darkline_daemon_end_to_end() {
    let dir = scratch("e2e");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let pdf = dir.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf()).unwrap();
    let mut d = Daemon::spawn(&cache);

    let ping = d.call("ping", json!({}));
    assert_eq!(ping["ok"], true);
    assert_eq!(ping["engine"], "darkline-ardia");

    let missing = d.call_err("open", json!({ "path": dir.join("nope.pdf") }));
    assert_eq!(missing["code"], 1006);
    assert_eq!(d.call_err("frobnicate", json!({}))["code"], -32601);

    let opened = d.call("open", json!({ "path": pdf }));
    let doc = opened["docId"].as_str().unwrap().to_string();
    assert_eq!(opened["pageCount"], 3);
    assert_eq!(opened["title"], "Darkline Sample");
    assert_eq!(opened["pages"][0]["width"], 612.0);
    assert_eq!(opened["pages"][0]["label"], "1");
    assert_eq!(opened["revision"], 0);

    let started = Instant::now();
    let queued = d.call(
        "renderTiles",
        json!({ "docId": doc, "generation": 1, "jobs": [
        { "page": 0, "scale": 1.0, "col": 0, "row": 0 },
        { "page": 0, "scale": 1.0, "col": 1, "row": 1 },
        { "page": 0, "scale": 0.25, "preview": true, "theme": "dark" },
        { "page": 1, "scale": 2.0, "col": 0, "row": 0, "theme": "sepia" },
        { "page": 2, "scale": 1.0, "col": 0, "row": 0, "theme": "invert" }
    ] }),
    );
    assert_eq!(queued["queued"], 5);
    d.event_until(|ev| tile_events(ev, 1).len() >= 5);
    let tile_ms = started.elapsed().as_millis();
    let tiles = tile_events(&d.events, 1)
        .into_iter()
        .cloned()
        .collect::<Vec<_>>();
    let mut bmp_count = 0;
    for t in &tiles {
        let p = &t["params"];
        assert_eq!(p["docId"], doc.as_str());
        match p["path"].as_str() {
            Some(path) => {
                check_bmp(path, p["w"].as_u64().unwrap(), p["h"].as_u64().unwrap());
                bmp_count += 1;
            }
            None => assert!(p["solid"].as_str().unwrap().starts_with('#')),
        }
    }
    assert!(bmp_count >= 3, "expected real BMP tiles, got {tiles:?}");
    let dark = tiles
        .iter()
        .find(|t| t["params"]["theme"] == "dark")
        .unwrap();
    assert_eq!(dark["params"]["preview"], true);
    assert_eq!(dark["params"]["w"], 153);
    let dark_bmp = std::fs::read(dark["params"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(
        &dark_bmp[54..57],
        &[0x1e, 0x1b, 0x1a],
        "dark theme maps white paper to #1a1b1e"
    );
    let blank = tiles.iter().find(|t| t["params"]["col"] == 1).unwrap();
    assert_eq!(blank["params"]["solid"], "#ffffff");
    assert!(blank["params"]["path"].is_null());
    eprintln!("tiles: {} events in {tile_ms} ms", tiles.len());

    d.events.clear();
    let again = d.call("renderTiles", json!({ "docId": doc, "generation": 2, "jobs": [{ "page": 0, "scale": 1.0, "col": 0, "row": 0 }] }));
    assert_eq!(again["queued"], 1);
    d.event_until(|ev| !tile_events(ev, 2).is_empty());

    let thumb = d.call(
        "renderThumbnail",
        json!({ "docId": doc, "page": 1, "maxPx": 128 }),
    );
    check_bmp(
        thumb["path"].as_str().unwrap(),
        thumb["w"].as_u64().unwrap(),
        thumb["h"].as_u64().unwrap(),
    );
    assert_eq!(thumb["h"], 128);

    let text = d.call("textPage", json!({ "docId": doc, "page": 0 }));
    assert_eq!(text["source"], "pdf");
    assert!(
        text["text"]
            .as_str()
            .unwrap()
            .contains("Search finds the word zebra")
    );
    assert!(text["words"].as_array().unwrap().len() > 10);
    let first_line = &text["lines"][0];
    assert_eq!(first_line["text"], "Introduction");
    let r = first_line["rect"].as_array().unwrap();
    assert!(
        r[1].as_f64().unwrap() > 60.0 && r[1].as_f64().unwrap() < 100.0,
        "page space is top-down: {r:?}"
    );

    let sel = d.call("selectText", json!({ "docId": doc, "startPage": 0, "startPt": [70.0, 75.0], "endPage": 0, "endPt": [400.0, 160.0], "granularity": "word" }));
    let sel_text = sel["text"].as_str().unwrap();
    assert!(sel_text.starts_with("Introduction"), "{sel_text}");
    assert!(sel_text.contains("Ardia reads documents"));
    assert!(!sel["markdown"].as_str().unwrap().is_empty());
    assert!(!sel["rectsByPage"]["0"].as_array().unwrap().is_empty());

    d.events.clear();
    let found = d.call(
        "find",
        json!({ "docId": doc, "searchId": 7, "query": "zebra" }),
    );
    assert_eq!(found["searchId"], 7);
    d.event_until(|ev| {
        ev.iter()
            .any(|e| e["event"] == "findProgress" && e["params"]["done"] == true)
    });
    let matches: Vec<Value> = d
        .events
        .iter()
        .filter(|e| e["event"] == "findProgress")
        .flat_map(|e| {
            e["params"]["matches"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect();
    assert_eq!(matches.len(), 3, "{matches:?}");
    assert!(
        matches
            .iter()
            .all(|m| m["snippet"].as_str().unwrap().contains("zebra"))
    );
    assert_eq!(matches[0]["rects"][0].as_array().unwrap().len(), 4);

    let outline = d.call("outline", json!({ "docId": doc }));
    let items = outline["items"].as_array().unwrap();
    assert_eq!(items.len(), 3);
    assert_eq!(items[1]["title"], "Methods");
    assert_eq!(items[1]["page"], 1);
    let generated = d.call("outline", json!({ "docId": doc, "generate": true }));
    assert_eq!(generated["generated"], true);

    let links = d.call("links", json!({ "docId": doc, "page": 0 }));
    assert_eq!(links["links"][0]["kind"], "page");
    assert_eq!(links["links"][0]["page"], 1);

    let flow = d.call("flow", json!({ "docId": doc }));
    let blocks = flow["blocks"].as_array().unwrap();
    assert!(
        blocks
            .iter()
            .any(|b| b["kind"] == "heading" || b["kind"] == "title"),
        "{blocks:?}"
    );
    assert!(blocks.iter().any(|b| {
        b["text"]
            .as_str()
            .unwrap()
            .contains("Tiles are drawn in parallel")
    }));

    let hl = d.call("edit", json!({ "docId": doc, "op": { "type": "highlight", "page": 0, "rects": [[72, 140, 250, 18]], "color": [1, 0.9, 0], "contents": "important" } }));
    assert_eq!(hl["dirty"], true);
    assert_eq!(hl["canUndo"], true);
    assert_eq!(hl["revision"], 1);
    let note = d.call("edit", json!({ "docId": doc, "op": { "type": "note", "page": 1, "rect": [500, 60, 20, 20], "contents": "Check this", "author": "Tester" } }));
    assert_eq!(note["revision"], 2);
    let annots = d.call("annots", json!({ "docId": doc }));
    let list = annots["annots"].as_array().unwrap();
    assert!(
        list.iter()
            .any(|a| a["subtype"] == "Highlight" && a["page"] == 0),
        "{list:?}"
    );
    assert!(
        list.iter().any(|a| a["subtype"] == "Text"
            && a["contents"] == "Check this"
            && a["author"] == "Tester"),
        "{list:?}"
    );

    let rotated = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "rotatePages", "pages": [2], "delta": 90 } }),
    );
    assert_eq!(rotated["pages"][2]["width"], 792.0);
    assert_eq!(rotated["pages"][2]["rotation"], 90);
    let undone = d.call("undo", json!({ "docId": doc }));
    assert_eq!(undone["pages"][2]["width"], 612.0);
    assert_eq!(undone["canRedo"], true);
    let redone = d.call("redo", json!({ "docId": doc }));
    assert_eq!(redone["pages"][2]["width"], 792.0);
    assert_eq!(redone["canRedo"], false);
    assert_eq!(redone["revision"], 5);

    d.events.clear();
    d.call("renderTiles", json!({ "docId": doc, "generation": 3, "jobs": [{ "page": 0, "scale": 1.0, "col": 0, "row": 0 }] }));
    d.event_until(|ev| !tile_events(ev, 3).is_empty());
    let edited_tile = tile_events(&d.events, 3)[0]["params"].clone();
    assert!(edited_tile["key"].as_str().unwrap().contains("-r5-"));

    let blank = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "insertBlank", "afterPage": 2 } }),
    );
    assert_eq!(blank["pageCount"], 4);
    let reordered = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "reorderPages", "order": [3, 0, 1, 2] } }),
    );
    assert_eq!(reordered["pageCount"], 4);
    let deleted = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "deletePages", "pages": [0] } }),
    );
    assert_eq!(deleted["pageCount"], 3);
    assert_eq!(deleted["pages"][2]["width"], 792.0);
    for op in [
        json!({ "type": "underline", "page": 0, "rects": [[72, 160, 200, 16]] }),
        json!({ "type": "freetext", "page": 1, "rect": [300, 400, 200, 40], "text": "Free text box", "fontSize": 14 }),
        json!({ "type": "ink", "page": 1, "strokes": [[[100, 500], [150, 520], [200, 500]]], "width": 3 }),
        json!({ "type": "shape", "page": 1, "kind": "rect", "rect": [80, 550, 100, 60] }),
        json!({ "type": "shape", "page": 1, "kind": "arrow", "start": [300, 600], "end": [400, 650] }),
        json!({ "type": "signature", "page": 1, "rect": [380, 700, 150, 50], "strokes": [[[0, 0], [10, 8], [20, 0], [30, 8]]] }),
    ] {
        d.call("edit", json!({ "docId": doc, "op": op }));
    }
    let page1 = d.call("annots", json!({ "docId": doc, "page": 1 }));
    let count = page1["annots"].as_array().unwrap().len();
    assert!(count >= 4, "{page1}");
    let square = page1["annots"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["subtype"] == "Square")
        .unwrap()["index"]
        .clone();
    let removed = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "deleteAnnot", "page": 1, "index": square } }),
    );
    assert_eq!(removed["dirty"], true);
    let after = d.call("annots", json!({ "docId": doc, "page": 1 }));
    assert_eq!(after["annots"].as_array().unwrap().len(), count - 1);
    assert!(
        !after["annots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["subtype"] == "Square")
    );
    let redacted = d.call("edit", json!({ "docId": doc, "op": { "type": "redact", "page": 0, "rects": [[60, 120, 500, 40]] } }));
    assert_eq!(redacted["dirty"], true);
    let red_text = d.call("textPage", json!({ "docId": doc, "page": 0 }));
    assert!(
        !red_text["text"]
            .as_str()
            .unwrap()
            .contains("Ardia reads documents"),
        "{}",
        red_text["text"]
    );

    let saved_path = dir.join("saved.pdf");
    let saved = d.call("save", json!({ "docId": doc, "path": saved_path }));
    assert_eq!(saved["dirty"], false);
    assert!(saved["bytes"].as_u64().unwrap() > 1000);
    let reopened = d.call("open", json!({ "path": saved_path }));
    assert_eq!(reopened["pageCount"], 3);
    assert_eq!(reopened["pages"][2]["rotation"], 90);
    let doc2 = reopened["docId"].as_str().unwrap().to_string();
    let saved_annots = d.call("annots", json!({ "docId": doc2 }));
    assert!(
        saved_annots["annots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["contents"] == "Check this"),
        "{saved_annots}"
    );

    let md_path = dir.join("out.md");
    let md = d.call(
        "export",
        json!({ "docId": doc2, "format": "markdown", "destPath": md_path }),
    );
    assert!(md["bytes"].as_u64().unwrap() > 20);
    let md_text = std::fs::read_to_string(&md_path).unwrap();
    assert!(md_text.contains("Tiles are drawn in parallel"), "{md_text}");
    let docx_path = dir.join("out.docx");
    let docx = d.call(
        "export",
        json!({ "docId": doc2, "format": "docx", "destPath": docx_path }),
    );
    let docx_bytes = std::fs::read(&docx_path).unwrap();
    assert_eq!(docx_bytes.len() as u64, docx["bytes"].as_u64().unwrap());
    assert_eq!(&docx_bytes[..2], b"PK");
    let txt_path = dir.join("out.txt");
    d.call(
        "export",
        json!({ "docId": doc2, "format": "text", "destPath": txt_path, "pages": [1] }),
    );
    assert!(
        std::fs::read_to_string(&txt_path)
            .unwrap()
            .contains("Another zebra appears")
    );
    let xlsx_path = dir.join("out.xlsx");
    d.call(
        "export",
        json!({ "docId": doc2, "format": "xlsx", "destPath": xlsx_path }),
    );
    assert_eq!(&std::fs::read(&xlsx_path).unwrap()[..2], b"PK");
    let png_path = dir.join("page.png");
    d.call(
        "export",
        json!({ "docId": doc2, "format": "png", "destPath": png_path, "pages": [0], "dpi": 72 }),
    );
    assert_eq!(&std::fs::read(&png_path).unwrap()[1..4], b"PNG");

    let layers = d.call("layers", json!({ "docId": doc2 }));
    assert!(layers["layers"].as_array().unwrap().is_empty());
    let attachments = d.call("attachments", json!({ "docId": doc2 }));
    assert!(attachments["attachments"].as_array().unwrap().is_empty());
    let forms = d.call("forms", json!({ "docId": doc2 }));
    assert!(forms["fields"].as_array().unwrap().is_empty());

    let bmp_files = || {
        std::fs::read_dir(&cache)
            .unwrap()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{doc}-"))
            })
            .count()
    };
    assert!(bmp_files() > 0);
    assert_eq!(d.call("close", json!({ "docId": doc }))["ok"], true);
    assert_eq!(bmp_files(), 0);
    assert_eq!(
        d.call_err("textPage", json!({ "docId": doc, "page": 0 }))["code"],
        1003
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn encrypted_documents_need_their_password() {
    let dir = scratch("crypt");
    let plain = dir.join("plain.pdf");
    std::fs::write(&plain, sample_pdf()).unwrap();
    let locked = encrypt(&plain, &dir.join("locked.pdf"));
    let mut d = Daemon::spawn(&dir);
    assert_eq!(d.call_err("open", json!({ "path": locked }))["code"], 1001);
    assert_eq!(
        d.call_err("open", json!({ "path": locked, "password": "wrong" }))["code"],
        1002
    );
    let ok = d.call("open", json!({ "path": locked, "password": "secret" }));
    assert_eq!(ok["pageCount"], 3);
    assert_eq!(ok["encrypted"], true);
    let _ = std::fs::remove_dir_all(&dir);
}

fn encrypt(src: &Path, dest: &Path) -> PathBuf {
    let bytes = std::sync::Arc::new(reader_ops::Bytes::open(src).unwrap());
    let doc = reader_ops::edit::open(bytes, None, Some(src)).unwrap();
    let encrypt = reader_ops::edit::EncryptOptions {
        user_password: "secret".into(),
        owner_password: "owner".into(),
        print: true,
        print_high_quality: true,
        modify: true,
        copy: true,
        annotate: true,
        fill_forms: true,
        accessibility: true,
        assemble: true,
        encrypt_metadata: true,
    };
    let options = reader_ops::edit::SaveOptions {
        encrypt: Some(encrypt),
        new_file: true,
        mode: reader_ops::edit::SaveMode::Rewrite,
        ..Default::default()
    };
    doc.save(dest, false, &options).unwrap();
    dest.to_path_buf()
}

#[test]
fn ocr_page_reads_rendered_text() {
    let dir = scratch("ocr");
    let pdf = dir.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf()).unwrap();
    let mut d = Daemon::spawn(&dir);
    let doc = d.call("open", json!({ "path": pdf }))["docId"]
        .as_str()
        .unwrap()
        .to_string();
    let id = d.send("ocrPage", json!({ "docId": doc, "page": 1, "embed": true }));
    let reply = d.wait(id);
    if cfg!(target_vendor = "apple") {
        let r = &reply["result"];
        assert!(r["words"].as_u64().unwrap() > 5, "{reply}");
        assert!(
            r["text"].as_str().unwrap().to_lowercase().contains("zebra"),
            "{reply}"
        );
        assert_eq!(r["revision"], 1);
        assert_eq!(r["status"]["dirty"], true);
    } else {
        assert!(
            reply.get("result").is_some() || reply["error"]["code"] == 1007,
            "{reply}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn newer_generation_supersedes_older_tiles() {
    let dir = scratch("gen");
    let pdf = dir.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf()).unwrap();
    let mut d = Daemon::spawn(&dir);
    let doc = d.call("open", json!({ "path": pdf }))["docId"]
        .as_str()
        .unwrap()
        .to_string();
    let mut heavy = Vec::new();
    for page in 0..3 {
        for col in 0..4 {
            for row in 0..5 {
                heavy.push(json!({ "page": page, "scale": 3.0, "col": col, "row": row }));
            }
        }
    }
    let first = d.send(
        "renderTiles",
        json!({ "docId": doc, "generation": 1, "jobs": heavy }),
    );
    let second = d.send(
        "renderTiles",
        json!({ "docId": doc, "generation": 2, "jobs": [
        { "page": 2, "scale": 1.5, "col": 0, "row": 0, "theme": "dark" },
        { "page": 2, "scale": 1.5, "col": 1, "row": 0, "theme": "dark" }
    ] }),
    );
    let stale = d.send(
        "renderTiles",
        json!({ "docId": doc, "generation": 1, "jobs": [{ "page": 0, "scale": 1.0 }] }),
    );
    assert_eq!(d.wait(first)["result"]["queued"], 60);
    assert_eq!(d.wait(second)["result"]["queued"], 2);
    assert_eq!(d.wait(stale)["result"]["queued"], 0);
    d.event_until(|ev| tile_events(ev, 2).len() >= 2);
    let names: std::collections::HashSet<String> = d
        .events
        .iter()
        .map(|e| e["params"]["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(names.len(), d.events.len(), "a tile was announced twice");
    assert!(
        tile_events(&d.events, 2)
            .iter()
            .all(|t| t["params"]["theme"] == "dark")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn closing_while_tiles_render_leaves_no_files_or_late_tiles() {
    let dir = scratch("close-race");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).unwrap();
    let pdf = dir.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf()).unwrap();
    let mut d = Daemon::spawn(&cache);
    let doc = d.call("open", json!({ "path": pdf }))["docId"]
        .as_str()
        .unwrap()
        .to_string();
    let mut heavy = Vec::new();
    for page in 0..3 {
        heavy.push(json!({ "page": page, "scale": 0.5, "preview": true }));
        for col in 0..4 {
            for row in 0..5 {
                heavy.push(json!({ "page": page, "scale": 3.0, "col": col, "row": row }));
            }
        }
    }
    let rendering = d.send(
        "renderTiles",
        json!({ "docId": doc, "generation": 1, "jobs": heavy }),
    );
    let thumb = d.send(
        "renderThumbnail",
        json!({ "docId": doc, "page": 1, "maxPx": 900 }),
    );
    let closing = d.send("close", json!({ "docId": doc }));
    let _ = d.wait(rendering);
    let _ = d.wait(thumb);
    assert_eq!(d.wait(closing)["result"]["ok"], true);
    let before = d.events.len();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(50));
        d.call("ping", json!({}));
    }
    let late: Vec<&Value> = d.events[before..]
        .iter()
        .filter(|e| e["params"]["docId"] == doc.as_str())
        .collect();
    assert!(late.is_empty(), "tiles announced after close: {late:?}");
    let left: Vec<String> = std::fs::read_dir(&cache)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&format!("{doc}-")))
        .collect();
    assert!(left.is_empty(), "closed document left {left:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ocr_never_embeds_into_a_document_that_changed_underneath_it() {
    let dir = scratch("ocr-race");
    let pdf = dir.join("sample.pdf");
    std::fs::write(&pdf, sample_pdf()).unwrap();
    let mut d = Daemon::spawn(&dir);
    let doc = d.call("open", json!({ "path": pdf }))["docId"]
        .as_str()
        .unwrap()
        .to_string();
    let ocr = d.send("ocrPage", json!({ "docId": doc, "page": 1, "embed": true }));
    let moved = d.call(
        "edit",
        json!({ "docId": doc, "op": { "type": "reorderPages", "order": [1, 0, 2] } }),
    );
    let reorder_revision = moved["revision"].as_u64().unwrap();
    let reply = d.wait(ocr);
    let status = d.call("undo", json!({ "docId": doc }));
    match reply.get("error") {
        Some(error) if error["code"] == 1005 => {
            assert_eq!(error["message"], "Document changed during OCR");
            assert_eq!(reorder_revision, 1);
            assert_eq!(status["canUndo"], false, "only the reorder was applied");
        }
        Some(error) => assert_eq!(error["code"], 1007, "{reply}"),
        None => {
            let text = reply["result"]["text"].as_str().unwrap().to_lowercase();
            assert!(
                !text.contains("methods") && !text.contains("page two"),
                "OCR embedded the old page 1 onto the reordered page: {reply}"
            );
            assert!(reply["result"]["revision"].as_u64().unwrap() > reorder_revision);
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
