//! Power and signal integrity: what supplies and loads a net, its DC drop, and a report about the signals.
use crate::run::{Res, bad, board, cancelled, err, failed, missing, params, parse};
use crate::{Access, CommandSpec, Effect};
use cc_model::*;
use cc_si::{drop, signal};
use serde_json::{Value, json};
use std::sync::Arc;

params! {
    Volts { pad: String, volts: f64 }
    Amps { pad: String, amps: f64 }
    SetNet { net: NetName, #[serde(default)] sources: Vec<Volts>, #[serde(default)] loads: Vec<Amps>, temperature: Option<f64>, rise: Option<f64>, plating: Option<Nm>, max_drop: Option<f64> }
    SetRise { rise_ns: Option<f64> }
    Drop { net: Option<NetName>, #[serde(default)] map: bool, limit: Option<usize> }
    Signals { nets: Option<Vec<NetName>>, rise_ns: Option<f64>, limit: Option<usize> }
}
macro_rules! command {
    ($id:literal, $label:literal, $icon:literal, $effect:ident, $input:literal) => {
        CommandSpec {
            id: $id,
            label: $label,
            icon: $icon,
            shortcut: None,
            effect: Effect::$effect,
            input: $input,
        }
    };
}
pub const COMMANDS: &[CommandSpec] = &[
    command!(
        "pi.set",
        "Set sources and loads of a net",
        "power",
        Edit,
        r#"{"type":"object","description":"Says where current enters and leaves a net on the board, for pi.drop; kept in the project. Replaces what was set for this net; without sources and loads the net is removed. For the return path set the ground net the same way: the pads where it leaves the board as sources of 0 V","properties":{"net":{"type":"string"},"sources":{"type":"array","items":{"type":"object","properties":{"pad":{"type":"string","description":"Such as U1.3"},"volts":{"type":"number"}},"required":["pad","volts"],"additionalProperties":false}},"loads":{"type":"array","items":{"type":"object","properties":{"pad":{"type":"string"},"amps":{"type":"number","minimum":0}},"required":["pad","amps"],"additionalProperties":false}},"temperature":{"type":"number","description":"Of the copper in °C; default 40"},"rise":{"type":"number","description":"How much warmer than the board a track may get, 2 to 100 °C; default 10"},"plating":{"type":"integer","description":"Copper in the holes of vias in nm; default 20000"},"max_drop":{"type":"number","description":"Largest drop allowed in volts; a larger one is a finding"}},"required":["net"],"additionalProperties":false}"#
    ),
    command!(
        "pi.drop",
        "DC drop and current density",
        "power",
        Read,
        r#"{"type":"object","description":"Solves the copper of a net with ngspice: voltage at each load, current in tracks, vias and the narrow places of pours against IPC-2152","properties":{"net":{"type":"string","description":"Default: every net of pi.set"},"limit":{"type":"integer","minimum":1,"description":"Tracks, vias and narrow places listed, closest to their limit first; default 5"},"map":{"type":"boolean","description":"Also volts and A/mm of every mesh cell, for drawing"}},"additionalProperties":false}"#
    ),
    command!(
        "si.set",
        "Set the rise time of the signals",
        "impedance",
        Edit,
        r#"{"type":"object","description":"Rise time of the fastest signals of the board, for si.report; null is the default of 1 ns","properties":{"rise_ns":{"type":["number","null"],"exclusiveMinimum":0}},"required":["rise_ns"],"additionalProperties":false}"#
    ),
    command!(
        "si.report",
        "Check signal integrity",
        "impedance",
        Read,
        r#"{"type":"object","description":"Impedance, delay, reference planes, return vias, stubs, skew and crosstalk along the longest path of each net, estimated with formulas","properties":{"nets":{"type":"array","items":{"type":"string"},"description":"Default: all nets with tracks that are no supply and not poured"},"rise_ns":{"type":"number","exclusiveMinimum":0,"description":"Default: the one of si.set"},"limit":{"type":"integer","minimum":1,"description":"Nets listed, slowest first; default 20"}},"additionalProperties":false}"#
    ),
];
/// `None` if the command is not one of this module's.
pub fn run(id: &str, v: &Value, next: &mut Arc<Project>, access: &Access) -> Option<Res<Value>> {
    Some(match id {
        "pi.set" => parse(v).and_then(|q| set(next, q)),
        "pi.drop" => parse(v).and_then(|q| dc(next, q, access)),
        "si.set" => parse::<SetRise>(v).and_then(|q| {
            let i = &mut Arc::make_mut(next).integrity;
            i.rise_ns = q.rise_ns;
            sound(i)?;
            Ok(json!({}))
        }),
        "si.report" => parse(v).and_then(|q| signals(next, q, access)),
        _ => return None,
    })
}
/// Refuses what a project file may not hold either.
fn sound(i: &Integrity) -> Res<()> {
    i.check().map_err(|(field, m)| bad(field, m))
}
fn pad_name(b: &Board, id: FootprintId, pad: &str) -> String {
    let f = b.footprints.get(&id).map_or("?", |f| f.designator.as_str());
    format!("{f}.{pad}")
}
/// The pads of a net as "U1.3".
fn pads_of(b: &Board, net: &NetName) -> Vec<(FootprintId, String)> {
    let all = b.footprints.iter();
    all.flat_map(|(id, f)| {
        f.nets
            .iter()
            .filter(|n| n.1 == net)
            .map(|n| (*id, n.0.clone()))
    })
    .collect()
}
fn set(next: &mut Arc<Project>, q: SetNet) -> Res<Value> {
    let b = board(next)?;
    let there = pads_of(b, &q.net);
    if q.sources.is_empty() && q.loads.is_empty() {
        let p = Arc::make_mut(next);
        let before = p.integrity.power.len();
        p.integrity.power.retain(|x| x.net != q.net);
        if p.integrity.power.len() == before {
            return Err(bad("sources", "Give at least one source and one load"));
        }
        return Ok(json!({}));
    }
    if q.sources.is_empty() || q.loads.is_empty() {
        let field = if q.loads.is_empty() {
            "loads"
        } else {
            "sources"
        };
        return Err(bad(field, "A net needs at least one source and one load"));
    }
    if there.is_empty() {
        return Err(bad(
            "net",
            format!(
                "No pad on the board belongs to net {}; see net.list",
                q.net.0
            ),
        ));
    }
    let mut taken = std::collections::BTreeSet::new();
    let mut find = |field: &str, name: &str, value: f64| -> Res<Terminal> {
        let own = there
            .iter()
            .find(|(id, n)| pad_name(b, *id, n) == name.trim());
        let (id, pad) = own.ok_or_else(|| {
            let mut has: Vec<String> = there.iter().map(|(id, n)| pad_name(b, *id, n)).collect();
            has.truncate(40);
            bad(
                field,
                format!(
                    "{name} is not a pad of net {}; it has: {}",
                    q.net.0,
                    has.join(", ")
                ),
            )
        })?;
        if !taken.insert((*id, pad.clone())) {
            return Err(bad(field, format!("{name} is given twice")));
        }
        Ok(Terminal {
            footprint: *id,
            pad: pad.clone(),
            value,
        })
    };
    let mut sources = Vec::new();
    for s in &q.sources {
        sources.push(find("sources", &s.pad, s.volts)?);
    }
    let mut loads = Vec::new();
    for l in &q.loads {
        loads.push(find("loads", &l.pad, l.amps)?);
    }
    let new = PowerNet {
        net: q.net.clone(),
        sources,
        loads,
        temperature: q.temperature.unwrap_or(40.0),
        rise: q.rise.unwrap_or(10.0),
        plating: q.plating.unwrap_or(Nm(20_000)),
        max_drop: q.max_drop,
    };
    let i = &mut Arc::make_mut(next).integrity;
    let all = &mut i.power;
    match all.iter_mut().find(|x| x.net == q.net) {
        Some(old) => *old = new,
        None => all.push(new),
    }
    sound(i)?;
    Ok(json!({}))
}
/// Four digits: the methods are not better than that.
fn short(v: f64) -> f64 {
    if v == 0.0 || !v.is_finite() {
        return 0.0;
    }
    let k = 10_f64.powi(3 - v.abs().log10().floor() as i32);
    let r = (v * k).round() / k;
    // Without the last digits that a division leaves.
    format!("{r:.12}").parse().unwrap_or(r)
}
/// The text of a check that did not work; the reason is for the user.
fn told(access: &Access, e: String) -> crate::CommandError {
    match cancelled(&access.cancel) {
        Err(stop) => stop,
        Ok(()) if e.contains("pour.fill") => err("stale_zones", e),
        Ok(()) => failed(e),
    }
}
fn dc(p: &Project, q: Drop, access: &Access) -> Res<Value> {
    let b = board(p)?;
    let all = &p.integrity.power;
    let nets: Vec<&PowerNet> = all
        .iter()
        .filter(|x| q.net.as_ref().is_none_or(|n| *n == x.net))
        .collect();
    if nets.is_empty() {
        let e = err(
            "not_set",
            "Say first where current enters and leaves the net: pi.set with its sources and loads",
        );
        return Err(crate::CommandError {
            field: q.net.map(|_| "net".into()),
            ..e
        });
    }
    let name = |id, pad: &str| pad_name(b, id, pad);
    let mut out = Vec::new();
    let mut findings = Vec::new();
    for set in nets {
        let r = drop::check(b, set, &name, &access.cancel)
            .map_err(|e| told(access, format!("Net {}: {e}", set.net.0)))?;
        findings.extend(drop::findings(&r, set));
        let list = |v: &[drop::Carrier]| -> Vec<Value> {
            let shown = v.iter().take(q.limit.unwrap_or(5));
            shown
                .map(|c| {
                    let mut o = json!({"at": c.at, "amps": short(c.amps), "limit": short(c.limit), "item": c.item});
                    match c.layer {
                        Some(l) => (o["layer"], o["width_mm"]) = (json!(l), json!(short(c.width))),
                        None => o["hole_mm"] = json!(short(c.width)),
                    }
                    o
                })
                .collect()
        };
        let loads = r.loads.iter().map(|l| {
            json!({"pad": l.pad, "at": l.at, "amps": short(l.amps), "volts": (l.volts * 1e6).round() / 1e6, "drop_mv": short(l.drop * 1e3), "mesh_error_mv": short(l.error * 1e3)})
        });
        let sources = r
            .sources
            .iter()
            .map(|s| json!({"pad": s.pad, "volts": s.volts, "amps": short(s.amps)}));
        let mut o = json!({
            "net": set.net,
            "loads": loads.collect::<Vec<_>>(),
            "sources": sources.collect::<Vec<_>>(),
            "tracks": list(&r.tracks),
            "vias": list(&r.vias),
            "necks": list(&r.necks),
            "tracks_not_measured": r.unmeasured,
            "watts": short(r.watts),
            "cell_mm": short(r.cell),
            "cells": r.cells,
            "temperature": set.temperature,
            "rise": set.rise,
        });
        // The narrowest one that carries current, whatever its share.
        if let Some(c) = r
            .tracks
            .iter()
            .min_by(|a, b| a.width.total_cmp(&b.width).then(b.amps.total_cmp(&a.amps)))
        {
            o["narrowest_track"] = list(std::slice::from_ref(c)).remove(0);
        }
        if q.map {
            o["map"] = json!(r.map);
        }
        out.push(o);
    }
    Ok(
        json!({"nets": out, "findings": findings, "method": [drop::RESISTANCE, drop::LIMIT, drop::LEFT_OUT]}),
    )
}
fn signals(p: &Project, q: Signals, access: &Access) -> Res<Value> {
    let b = board(p)?;
    sound(&Integrity {
        rise_ns: q.rise_ns,
        ..Default::default()
    })?;
    for n in q.nets.iter().flatten() {
        if !b.tracks.values().any(|t| t.net.as_ref() == Some(n)) {
            return Err(CommandNet(n).into());
        }
    }
    let rise = q.rise_ns.or(p.integrity.rise_ns).unwrap_or(signal::RISE);
    let name = |id, pad: &str| pad_name(b, id, pad);
    let r = signal::check(p, rise, q.nets.as_deref(), &name, &access.cancel)
        .map_err(|e| told(access, e))?;
    let nets = r.nets.iter().take(q.limit.unwrap_or(20)).map(|s| {
        let mut o = json!({
            "net": s.net, "from": s.from, "to": s.to, "at": s.at, "length_mm": short(s.length), "delay_ps": short(s.delay),
            "long": s.long, "widths": s.widths, "layers": s.layers, "vias": s.vias, "stub_mm": short(s.stub), "no_plane_mm": short(s.no_plane),
        });
        if let Some((lo, hi)) = s.ohms {
            o["ohms"] = json!([short(lo), short(hi)]);
        }
        if let Some(c) = s.crosstalk.as_ref().filter(|c| c.percent >= 1.0) {
            o["crosstalk"] = json!({"net": c.net, "percent": short(c.percent), "length_mm": short(c.length)});
        }
        if s.open > 0 {
            o["unrouted_pads"] = json!(s.open);
        }
        o
    });
    let groups = r.groups.iter().map(|g| {
        let mut o = json!({"name": g.name, "pair": g.pair, "skew_ps": short(g.skew), "fastest": g.fastest, "slowest": g.slowest});
        if let Some(z) = g.ohms {
            o["differential_ohms"] = json!(short(z));
        }
        o
    });
    Ok(json!({
        "rise_ns": r.rise_ns,
        "count": r.nets.len(),
        "long": r.nets.iter().filter(|s| s.long).count(),
        "nets": nets.collect::<Vec<_>>(),
        "groups": groups.collect::<Vec<_>>(),
        "findings": r.findings,
        "method": signal::METHODS,
    }))
}
/// A net without tracks.
struct CommandNet<'a>(&'a NetName);
impl From<CommandNet<'_>> for crate::CommandError {
    fn from(n: CommandNet) -> Self {
        crate::CommandError {
            field: Some("nets".into()),
            ..missing(&format!("tracks of net {}", n.0.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::Session;
    use cc_model::*;
    use serde_json::{Value, json};
    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e:?}"))
    }
    fn routed() -> Session {
        let mut s = Session::new(samples::divider());
        run(&mut s, "route.auto", json!({}));
        s
    }
    #[test]
    fn the_drop_of_a_net_from_setting_it_to_the_figures() {
        let mut s = routed();
        let fail = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_err();
        assert_eq!(fail(&mut s, "pi.drop", json!({})).code, "not_set");
        let e = fail(
            &mut s,
            "pi.set",
            json!({"net": "in", "sources": [{"pad": "V1.9", "volts": 5}], "loads": [{"pad": "R1.1", "amps": 1}]}),
        );
        assert!(
            e.message.contains("V1.1") && e.field.as_deref() == Some("sources"),
            "{e:?}"
        );
        assert_eq!(
            fail(
                &mut s,
                "pi.set",
                json!({"net": "in", "sources": [{"pad": "V1.1", "volts": 5}]})
            )
            .field
            .as_deref(),
            Some("loads")
        );
        let q = json!({"net": "in", "sources": [{"pad": "V1.1", "volts": 5}], "loads": [{"pad": "R1.1", "amps": 0.5}], "max_drop": 0.0001});
        let steps = s.undo_depth();
        run(&mut s, "pi.set", q.clone());
        run(&mut s, "pi.set", q);
        assert_eq!(
            (s.undo_depth(), s.project().integrity.power.len()),
            (steps + 1, 1)
        );
        let v = run(&mut s, "pi.drop", json!({}));
        println!("{v:#}");
        let l = &v["nets"][0]["loads"][0];
        assert_eq!(l["pad"], "R1.1");
        assert!((0.1..50.0).contains(&l["drop_mv"].as_f64().unwrap()));
        assert_eq!(v["findings"][0]["code"], "pi-drop");
        assert!(v["nets"][0]["map"].is_null() && v.to_string().len() < 5000);
        let v = run(&mut s, "pi.drop", json!({"net": "in", "map": true}));
        assert!(v["nets"][0]["map"][0]["cells"].as_array().unwrap().len() > 100);
        assert_eq!(s.undo_depth(), steps + 1);
        // It is saved with the project, and only then.
        let dir =
            std::env::temp_dir().join(format!("cc-integrity-{}", String::from(SheetId::new())));
        io::save(s.project(), &dir).unwrap();
        assert_eq!(io::load(&dir).unwrap().integrity, s.project().integrity);
        // A file may not hold what the command refuses.
        let file = dir.join("project.ccraft");
        let text = std::fs::read_to_string(&file).unwrap();
        let bad = text.replace("\"temperature\": 40.0", "\"temperature\": -300.0");
        assert_ne!(bad, text);
        std::fs::write(&file, bad).unwrap();
        assert!(io::load(&dir).unwrap_err().contains("temperature"));
        std::fs::write(&file, text).unwrap();
        let cold = json!({"net": "in", "sources": [{"pad": "V1.1", "volts": 5}], "loads": [{"pad": "R1.1", "amps": 1}], "temperature": -300});
        assert_eq!(
            fail(&mut s, "pi.set", cold).field.as_deref(),
            Some("temperature")
        );
        // The setting goes with the net when that gets another name.
        let p = s.project().clone();
        let mut wires = p.sheets[&p.root].wires.iter();
        let wire = wires
            .find(|w| w.1.net_name.as_deref() == Some("in"))
            .unwrap()
            .0;
        run(
            &mut s,
            "net.rename",
            json!({"sheet": p.root, "wire": wire, "name": "VIN"}),
        );
        run(&mut s, "board.update_from_schematic", json!({}));
        assert_eq!(s.project().integrity.power[0].net, NetName("VIN".into()));
        assert_eq!(run(&mut s, "pi.drop", json!({}))["nets"][0]["net"], "VIN");
        run(&mut s, "edit.undo", json!({}));
        if s.project().integrity.power[0].net.0 != "in" {
            run(&mut s, "edit.undo", json!({}));
        }
        run(&mut s, "pi.set", json!({"net": "in"}));
        io::save(s.project(), &dir).unwrap();
        assert!(
            !std::fs::read_to_string(dir.join("project.ccraft"))
                .unwrap()
                .contains("integrity")
        );
        std::fs::remove_dir_all(&dir).unwrap();
        // A moved part keeps its setting, a part that is gone is named.
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "route.unroute", json!({}));
        let e = fail(&mut s, "pi.drop", json!({}));
        assert!(
            e.message.contains("R1.1") && e.message.contains("no copper"),
            "{e:?}"
        );
    }
    #[test]
    fn the_report_about_signals_is_short() {
        let mut s = routed();
        let v = run(&mut s, "si.report", json!({}));
        println!("{v:#}");
        assert_eq!(
            (v["rise_ns"].as_f64(), v["count"].as_u64()),
            (Some(1.0), Some(2))
        );
        assert!(v["nets"][0]["delay_ps"].as_f64().unwrap() > 10.0 && v["long"] == 0);
        run(&mut s, "si.set", json!({"rise_ns": 0.05}));
        let v = run(&mut s, "si.report", json!({"nets": ["in"]}));
        assert_eq!(
            (v["rise_ns"].as_f64(), v["count"].as_u64()),
            (Some(0.05), Some(1))
        );
        // No plane on this board: said once.
        let codes: Vec<&str> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["code"].as_str().unwrap())
            .collect();
        assert_eq!(codes.iter().filter(|c| **c == "si-no-plane").count(), 1);
        for q in [
            json!({"rise_ns": 0}),
            json!({"nets": ["nothing"]}),
            json!({"rise": 1}),
        ] {
            assert!(s.execute("si.report", &q).is_err(), "{q}");
        }
        run(&mut s, "pour.create", json!({"net": "0", "layer": 31}));
        let e = s.execute("si.report", &json!({})).unwrap_err();
        assert_eq!(e.code, "stale_zones");
        run(&mut s, "pour.fill", json!({}));
        assert!(run(&mut s, "si.report", json!({}))["nets"][0]["ohms"].is_array());
    }
}
