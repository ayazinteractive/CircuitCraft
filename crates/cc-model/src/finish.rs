//! How the maker finishes the board and its vias.
use crate::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cover {
    /// Under the solder mask.
    Covered,
    Open,
}
/// What is in the hole of a via. For the maker only: no copper and no opening changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hole {
    #[default]
    Empty,
    /// Closed part of the way, with solder mask or resin.
    Plugged,
    /// Filled all the way with resin.
    Filled,
    /// Filled and plated over: solder can stand on it.
    Capped,
}
/// What is not said here comes from the net class, then from the board, then it is covered and empty.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ViaFinish {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub front: Option<Cover>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub back: Option<Cover>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hole: Option<Hole>,
}
impl ViaFinish {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
    pub fn or(self, base: Self) -> Self {
        ViaFinish {
            front: self.front.or(base.front),
            back: self.back.or(base.back),
            hole: self.hole.or(base.hole),
        }
    }
    pub fn done(self) -> ViaDone {
        ViaDone {
            open: [self.front, self.back].map(|c| c == Some(Cover::Open)),
            hole: self.hole.unwrap_or_default(),
        }
    }
}
/// What is made of a via.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViaDone {
    /// Without solder mask on the front and on the back.
    pub open: [bool; 2],
    pub hole: Hole,
}
impl ViaDone {
    /// With the name IPC-4761 has for it.
    pub fn words(&self) -> &'static str {
        match (self.hole, self.open) {
            (Hole::Empty, [false, false]) => {
                "Covered with solder mask on both sides (IPC-4761 type I-b)"
            }
            (Hole::Empty, [true, false]) => "Covered on the back only (IPC-4761 type I-a)",
            (Hole::Empty, [false, true]) => "Covered on the front only (IPC-4761 type I-a)",
            (Hole::Empty, [true, true]) => "Open on both sides",
            (Hole::Plugged, [true, true]) => "Plugged, open on both sides (IPC-4761 type III)",
            (Hole::Plugged, [false, false]) => {
                "Plugged and covered on both sides (IPC-4761 type IV-b)"
            }
            (Hole::Plugged, [true, false]) => {
                "Plugged, covered on the back only (IPC-4761 type IV-a)"
            }
            (Hole::Plugged, _) => "Plugged, covered on the front only (IPC-4761 type IV-a)",
            (Hole::Filled, [true, true]) => "Filled, open on both sides (IPC-4761 type V)",
            (Hole::Filled, [false, false]) => {
                "Filled and covered on both sides (IPC-4761 type VI-b)"
            }
            (Hole::Filled, [true, false]) => {
                "Filled, covered on the back only (IPC-4761 type VI-a)"
            }
            (Hole::Filled, _) => "Filled, covered on the front only (IPC-4761 type VI-a)",
            (Hole::Capped, _) => "Filled and capped with copper (IPC-4761 type VII)",
        }
    }
}
/// The finish of every via of a project; the default covers all.
#[derive(Clone, Debug, Default)]
pub struct ViaRules<'a> {
    nets: BTreeMap<&'a NetName, ViaFinish>,
    board: ViaFinish,
}
impl ViaRules<'_> {
    /// What a via of this net gets that says nothing itself.
    pub fn base(&self, net: Option<&NetName>) -> ViaFinish {
        let own = net.and_then(|n| self.nets.get(n)).copied();
        own.unwrap_or_default().or(self.board)
    }
    pub fn of(&self, v: &Via) -> ViaDone {
        made(v, self.base(v.net.as_ref()))
    }
}
fn made(v: &Via, base: ViaFinish) -> ViaDone {
    let mut done = v.finish.or(base).done();
    // A side the via does not reach has no copper to open.
    done.open[0] &= v.from.min(v.to) == F_CU;
    done.open[1] &= v.from.max(v.to) == B_CU;
    done
}
impl Board {
    /// The finish of a via on the board of `Project::resolved`, where the vias have what their classes say.
    pub fn via(&self, v: &Via) -> ViaDone {
        made(v, self.finish.vias)
    }
}
impl Project {
    /// Moves what the net classes say about vias onto the vias.
    pub(crate) fn finish_vias(&mut self) {
        let rules = self.via_rules();
        let Some(b) = &self.board else { return };
        let all = b.vias.iter();
        let all = all.map(|(id, v)| (*id, v.finish.or(rules.base(v.net.as_ref()))));
        let all: Vec<_> = all.collect();
        let vias = self.board.iter_mut().flat_map(|b| &mut b.vias);
        vias.zip(all).for_each(|((_, v), (_, f))| v.finish = f);
        for c in self.classes.values_mut() {
            c.vias = ViaFinish::default();
        }
    }
    pub fn via_rules(&self) -> ViaRules<'_> {
        let mut nets: BTreeMap<&NetName, ViaFinish> = BTreeMap::new();
        for c in self.classes.values().filter(|c| !c.vias.is_default()) {
            for n in &c.nets {
                let e = nets.entry(n).or_default();
                *e = e.or(c.vias);
            }
        }
        let board = self.board.as_ref().map(|b| b.finish.vias);
        ViaRules {
            nets,
            board: board.unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MaskColor {
    #[default]
    Green,
    Black,
    White,
    Blue,
    Red,
}
/// What covers the bare copper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadFinish {
    #[default]
    Gold,
    Tin,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BoardFinish {
    #[serde(skip_serializing_if = "ViaFinish::is_default")]
    pub vias: ViaFinish,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskColor>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pads: Option<PadFinish>,
    /// Parts may not be higher, above their own side.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_limit: Option<Nm>,
}
impl BoardFinish {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_via_asks_its_class_then_the_board() {
        let mut p = samples::divider();
        let net = NetName("in".into());
        let mut v = Via {
            net: Some(net.clone()),
            at: Pt::default(),
            size: Nm(800_000),
            drill: Nm(400_000),
            from: F_CU,
            to: B_CU,
            locked: false,
            finish: ViaFinish::default(),
        };
        assert_eq!(p.via_rules().of(&v), ViaDone::default());
        let old = serde_json::to_string(&p).unwrap();
        assert!(!old.contains("finish") && !serde_json::to_string(&v).unwrap().contains("finish"));
        p.board.as_mut().unwrap().finish.vias = ViaFinish {
            front: Some(Cover::Open),
            back: Some(Cover::Open),
            hole: None,
        };
        let class = NetClass {
            name: "Power".into(),
            nets: vec![net],
            limits: Limits::default(),
            soft_width: false,
            soft_via: false,
            vias: ViaFinish {
                back: Some(Cover::Covered),
                hole: Some(Hole::Filled),
                ..Default::default()
            },
        };
        p.classes.insert(ClassId(1), class);
        let of = |p: &Project, v: &Via| p.via_rules().of(v);
        assert_eq!(of(&p, &v).open, [true, false]);
        assert_eq!(of(&p, &v).hole, Hole::Filled);
        v.finish.front = Some(Cover::Covered);
        assert_eq!(of(&p, &v).open, [false, false]);
        assert!(of(&p, &v).words().contains("VI-b"));
        // The outputs see only the board.
        p.board.as_mut().unwrap().vias.insert(ViaId(1), v.clone());
        let out = p.resolved();
        let b = out.board.as_ref().unwrap();
        assert_eq!(b.via(&b.vias[&ViaId(1)]), of(&p, &v));
        // Another net has only what the board says, and a buried end stays shut.
        (v.net, v.finish, v.from) = (None, ViaFinish::default(), LayerId(1));
        assert_eq!(of(&p, &v).open, [false, true]);
        let text = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Project>(&text).unwrap(), p);
    }
}
