//! PDF, BOM and pick and place, and the parts of the Gerber files that only new kinds of drawing reach.
use cc_model::*;
use std::collections::BTreeMap;

/// Reads the file the way a strict reader does: from the end, through the cross-reference table.
fn objects(pdf: &[u8]) -> Vec<String> {
    // One char per byte, so offsets stay valid.
    let text: String = pdf.iter().map(|b| char::from(*b)).collect();
    let at: Vec<usize> = text.char_indices().map(|c| c.0).collect();
    let from = |byte: usize| &text[at[byte]..];
    let tail = &text[text.rfind("startxref\n").unwrap()..];
    let start: usize = tail.lines().nth(1).unwrap().parse().unwrap();
    assert!(tail.ends_with("%%EOF\n"));
    let table = from(start);
    let mut lines = table.split_inclusive('\n');
    assert_eq!(lines.next(), Some("xref\n"));
    let count: usize = lines.next().unwrap().trim()[2..].parse().unwrap();
    assert_eq!(lines.next(), Some("0000000000 65535 f \n"));
    let mut out = Vec::new();
    for i in 1..count {
        let l = lines.next().unwrap();
        assert!(l.len() == 20 && l.ends_with(" 00000 n \n"), "{l:?}");
        let body = from(l[..10].parse().unwrap());
        let body = body.strip_prefix(&format!("{i} 0 obj\n")).unwrap();
        let body = &body[..body.find("\nendobj\n").unwrap()];
        if let Some((head, data)) = body.split_once("stream\n") {
            let n = head.split_once("/Length ").unwrap().1;
            let n: usize = n.split(' ').next().unwrap().parse().unwrap();
            assert_eq!(&data[n..], "\nendstream", "object {i}");
        }
        out.push(body.to_owned());
    }
    assert!(table.contains(&format!("/Size {count} ")));
    // Every reference leads somewhere.
    for o in &out {
        let words: Vec<&str> = o
            .split(|c: char| c.is_whitespace() || "[]<>".contains(c))
            .collect();
        for w in words.windows(3).filter(|w| w[2] == "R") {
            let n: usize = w[0].parse().unwrap();
            assert!((1..count).contains(&n), "{o}");
        }
    }
    out
}
fn pages(o: &[String]) -> usize {
    o.iter().filter(|o| o.contains("/Type /Page ")).count()
}
fn set(p: &mut Project, designator: &str, key: &str, value: &str) {
    let all = p.sheets.values_mut().flat_map(|s| s.symbols.values_mut());
    for s in all.filter(|s| s.designator == designator) {
        s.fields.insert(key.into(), value.into());
    }
}
fn file(p: &Project, name: &str) -> String {
    let files = cc_fab::gerbers(p).unwrap();
    let f = files.into_iter().find(|f| f.0 == name).unwrap();
    String::from_utf8(f.1).unwrap()
}

#[test]
fn the_pdf_is_sound_and_searchable() {
    let mut p = samples::divider();
    p.info.insert("title".into(), "Güç (kartı) 10 kΩ".into());
    p.info.insert("author".into(), "Ayşe Yılmaz".into());
    p.sheets.insert(
        SheetId(5),
        Sheet {
            name: "漢".into(),
            ..Default::default()
        },
    );
    let layers = cc_fab::board_layers(&p);
    assert_eq!(
        layers,
        [
            F_CU, B_CU, F_MASK, B_MASK, F_SILK, B_SILK, F_PASTE, B_PASTE, EDGE
        ]
    );
    let o = objects(&cc_fab::pdf(&p, true, Some(&layers)).unwrap());
    // Two sheets, the parts list, two assembly drawings, all layers, nine layers and the fabrication notes.
    assert_eq!(pages(&o), 2 + 1 + 2 + 1 + 9 + 1);
    let all = o.join("\n");
    for text in [
        "(R1) Tj",
        "(330) Tj",
        "(GND) Tj",
        "(G\\374\\347 \\(kart) Tj",
        "(2:1) Tj",
        "(1 of 16) Tj",
        "(Board edge and drill drawing) Tj",
    ] {
        assert!(all.contains(text), "{text}");
    }
    // The letters outside WinAnsi are glyphs of ours that name their character.
    for unicode in ["<03A9>", "<0131>", "<015F>", "<6F22>"] {
        assert!(all.contains(unicode), "{unicode}");
    }
    assert!(all.contains("/MediaBox [0 0 841.890 595.276]"));
    // Every page has a bookmark, every layer can be hidden, and R1 leads to its line in the list and back.
    assert_eq!(all.matches("/Parent ").count(), 2 * 16);
    assert_eq!(all.matches("/Type /OCG ").count(), 9);
    assert_eq!(
        (all.matches(" BDC").count(), all.matches("\nEMC").count()),
        (9, 9)
    );
    assert!(all.contains("/OCProperties") && all.contains("/Outlines"));
    let page = |o: &&String| o.contains("/Type /Page ");
    let links: Vec<usize> = o
        .iter()
        .filter(page)
        .map(|o| o.matches("/Subtype /Link").count())
        .collect();
    let parts = p
        .symbols()
        .filter(|(_, s)| !s.designator.starts_with('#'))
        .count();
    assert!(
        links[0] >= links[2] && links[2] > 0 && links[2] <= parts,
        "{links:?}"
    );
    assert_eq!(links[3..].iter().sum::<usize>(), 0);
    // Nothing at all is still a valid page.
    let mut empty = Project::default();
    assert!(cc_fab::pdf(&empty, true, None).is_err());
    empty.sheets.insert(SheetId(0), Sheet::default());
    assert_eq!(
        pages(&objects(&cc_fab::pdf(&empty, true, None).unwrap())),
        1
    );
}
#[test]
fn the_pdf_scales_a_large_board_and_refuses_old_fills() {
    let mut p = samples::divider();
    let b = p.board.as_mut().unwrap();
    b.outline = vec![Drawing {
        layer: EDGE,
        width: Nm(0),
        kind: DrawingKind::Circle {
            c: Pt::mm(200.0, 200.0),
            r: Nm::mm(190.0),
        },
    }];
    let zone = Zone {
        net: None,
        layers: vec![B_CU],
        outline: vec![],
        priority: 0,
        keepout: false,
        fill: BTreeMap::new(),
        filled_at: None,
    };
    b.zones.insert(ZoneId(1), zone);
    let e = cc_fab::pdf(&p, false, Some(&[B_CU])).unwrap_err();
    assert!(e.contains("pour.fill"), "{e}");
    let all = objects(&cc_fab::pdf(&p, false, Some(&[F_SILK])).unwrap()).join("\n");
    assert!(all.contains("(1:5) Tj") && !all.contains("(1:1) Tj"));
    let e = cc_fab::pdf(&p, false, Some(&[LayerId(5)])).unwrap_err();
    assert!(e.contains("no layer 5"), "{e}");
    let f = cc_fab::facts(&p).unwrap();
    assert_eq!(
        (f.copper_layers, f.size, f.track, f.drill),
        (2, Pt::mm(380.0, 380.0), None, Some(Nm::mm(1.0)))
    );
}
#[test]
fn parts_that_are_not_fitted_are_left_out() {
    let mut p = samples::divider();
    let paste = file(&p, "paste-top.gbr").matches("D03*").count();
    set(&mut p, "R2", "dnp", "Yes");
    assert_eq!(file(&p, "paste-top.gbr").matches("D03*").count(), paste - 2);
    // The copper and the mask stay.
    let full = samples::divider();
    for name in ["copper-L1.gbr", "mask-top.gbr"] {
        assert_eq!(file(&p, name), file(&full, name));
    }
    let places = cc_fab::pick_place_csv(&p);
    assert!(
        !places.contains("R2") && places.contains("R1,330,0805,17.000000,-8.000000,0,top"),
        "{places}"
    );
    let o = objects(&cc_fab::pdf(&p, true, Some(&[])).unwrap()).join("\n");
    assert!(o.contains("(Not fitted) Tj") && o.contains("(Crossed out, not fitted: R2) Tj"));
    let bom = cc_fab::bom(&p, &[]).unwrap();
    let last = bom.lines.last().unwrap();
    assert!(!last.fitted && last.designators == ["R2"]);
    assert_eq!(bom.lines.iter().filter(|l| l.fitted).count(), 3);
    let html = bom.html(&p);
    let (fitted, absent) = html.split_once("<h2>Not fitted</h2>").unwrap();
    assert!(fitted.contains(">R1<") && !fitted.contains(">R2<") && absent.contains(">R2<"));
}
#[test]
fn bom_groups_by_what_is_bought() {
    let mut p = samples::divider();
    // Same value and footprint, but a resistor and a diode are not one purchase.
    for d in ["R1", "R2", "D1"] {
        set(&mut p, d, "value", "10");
    }
    let lines = |p: &Project, g: &[&str]| -> Vec<String> {
        let g: Vec<String> = g.iter().map(|g| (*g).into()).collect();
        let b = cc_fab::bom(p, &g).unwrap();
        b.lines.iter().map(|l| l.designators.join(" ")).collect()
    };
    assert_eq!(lines(&p, &[]), ["D1", "R1 R2", "V1"]);
    assert_eq!(lines(&p, &["Value"]), ["D1 R1 R2", "V1"]);
    set(&mut p, "R1", "MPN", "RC-1");
    set(&mut p, "R2", "Part Number", "RC-2");
    set(&mut p, "R2", "tolerance", "1 %");
    set(&mut p, "R2", "library", "Device:R");
    set(&mut p, "R2", "Datasheet", "javascript:alert(1)");
    set(&mut p, "R1", "Datasheet", "https://example.com/<a>");
    assert_eq!(lines(&p, &[]), ["D1", "R1", "R2", "V1"]);
    assert!(cc_fab::bom(&p, &["colour".into()]).is_err());
    let csv = cc_fab::bom_csv(&p);
    let head = "Designators,Quantity,Value,Footprint,Description,Manufacturer,Part number,Datasheet,Tolerance,Fitted\r\n";
    assert!(csv.starts_with(head), "{csv}");
    assert!(
        csv.contains("R2,1,10,0805,,,RC-2,javascript:alert(1),1 %,yes\r\n"),
        "{csv}"
    );
    let html = cc_fab::bom(&p, &[]).unwrap().html(&p);
    assert!(html.contains("<a href=\"https://example.com/&lt;a&gt;\""));
    assert!(!html.contains("href=\"javascript"));
}
#[test]
fn shapes_and_text_reach_every_layer() {
    let mut p = samples::divider();
    let before = cc_fab::gerbers(&p).unwrap();
    let layers = [
        F_CU,
        B_CU,
        F_MASK,
        B_MASK,
        F_PASTE,
        B_PASTE,
        F_SILK,
        B_SILK,
        EDGE,
        LayerId(49),
        LayerId(41),
    ];
    let b = p.board.as_mut().unwrap();
    for (i, layer) in (1..).zip(layers) {
        let at = Pt::mm(20.0, 25.0);
        let text = DrawingKind::Text {
            at,
            text: "L".into(),
            height: Nm::mm(6.0),
            rot: Angle(0),
        };
        // A teardrop: a filled polygon without a pen.
        let outer = vec![Pt::mm(1.0, 1.0), Pt::mm(3.0, 1.0), Pt::mm(2.0, 3.0)];
        let drop = DrawingKind::Poly(Poly {
            outer,
            holes: vec![],
        });
        for (k, kind) in [(0, text), (100, drop)] {
            b.drawings.insert(
                ShapeId(i + k),
                Drawing {
                    layer,
                    width: Nm(0),
                    kind,
                },
            );
        }
    }
    let after = cc_fab::gerbers(&p).unwrap();
    assert_eq!(after.len(), before.len() + 2);
    for (name, bytes) in after.iter().filter(|f| f.0.ends_with(".gbr")) {
        let text = String::from_utf8(bytes.clone()).unwrap();
        // The upright of the L is on the left, or on the right when read from below.
        let x = if name.contains("bottom") || name == "copper-L2.gbr" {
            22
        } else {
            18
        };
        assert!(
            text.contains(&format!(
                "X{x}000000Y-22000000D02*\nG01*\nX{x}000000Y-28000000D01*"
            )),
            "{name}\n{text}"
        );
        assert!(text.contains("X1000000Y-1000000D02*"), "{name}");
        if name != "edge.gbr" {
            assert!(text.contains("G36*"), "{name}");
        }
    }
    let other = after.iter().find(|f| f.0 == "layer-41.gbr").unwrap();
    assert!(String::from_utf8_lossy(&other.1).contains("OtherDrawing,Layer 41*"));
}
#[test]
fn a_board_without_a_schematic_still_has_a_parts_list() {
    let mut p = samples::divider();
    p.sheets.clear();
    let b = p.board.as_mut().unwrap();
    b.footprints.values_mut().for_each(|f| f.symbol = None);
    let r2 = b.footprints.values_mut().find(|f| f.designator == "R2");
    r2.unwrap().not_fitted = true;
    let bom = cc_fab::bom(&p, &[]).unwrap();
    let find = |d: &str| bom.lines.iter().find(|l| l.designators == [d]).unwrap();
    assert!(find("R1").fitted && !find("R2").fitted);
    assert_eq!(find("R1").cells[..2], ["", "0805"]);
    // The same parts as in pick and place.
    let places = cc_fab::pick_place_csv(&p);
    let fitted = bom.lines.iter().filter(|l| l.fitted);
    assert_eq!(
        fitted.map(|l| l.designators.len()).sum::<usize>(),
        places.lines().count() - 1
    );
    p.panel = Some(Panel::default());
    let (_, files) = cc_fab::panel_files(&p).unwrap();
    let list = &files
        .iter()
        .find(|f| f.0 == "assembly/bom-panel.csv")
        .unwrap()
        .1;
    assert!(String::from_utf8_lossy(list).contains("\"R1_1,R1_2,R1_3,R1_4\",4,,0805"));
}

/// Twenty sheets of a hundred parts each. The time limit only holds in release builds.
#[test]
fn twenty_sheets_print_quickly() {
    let mut p = samples::divider();
    let sheet = p.sheets.values().next().unwrap().clone();
    let mut n = 0;
    for i in 0..20u32 {
        let mut s = Sheet {
            name: format!("Sheet {i}"),
            paper: "A3".into(),
            ..Default::default()
        };
        for k in 0..25 {
            let by = Pt::mm(f64::from(k % 5) * 70.0, f64::from(k / 5) * 50.0);
            for y in sheet.symbols.values() {
                n += 1;
                let mut y = y.clone();
                y.at = y.at + by;
                y.designator = format!("R{n}");
                s.symbols.insert(SymbolId(10_000 + n), y);
            }
            for w in sheet.wires.values() {
                n += 1;
                let mut w = w.clone();
                w.path.iter_mut().for_each(|q| *q = *q + by);
                s.wires.insert(WireId(10_000 + n), w);
            }
        }
        p.sheets.insert(SheetId(100 + u128::from(i)), s);
    }
    let clock = std::time::Instant::now();
    let bytes = cc_fab::pdf(&p, true, None).unwrap();
    let took = clock.elapsed();
    println!("{n} parts and wires, {} kB in {took:?}", bytes.len() / 1000);
    if !cfg!(debug_assertions) {
        assert!(took.as_secs_f64() < 2.0);
    }
    assert!(pages(&objects(&bytes)) > 21);
}
