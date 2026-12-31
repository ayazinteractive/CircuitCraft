use cc_engine::Effect;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    AskFirst,
    MakeEdits,
    DoEverything,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    Ask,
    Refuse,
}
pub fn decide(mode: Mode, planning: bool, effect: Effect) -> Verdict {
    match (planning, effect, mode) {
        (_, Effect::Read, _) => Verdict::Allow,
        (true, _, _) => Verdict::Refuse,
        (_, _, Mode::DoEverything) => Verdict::Allow,
        (_, Effect::Edit | Effect::File, Mode::MakeEdits) => Verdict::Allow,
        _ => Verdict::Ask,
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode::*, Verdict::*, *};

    #[test]
    fn every_cell() {
        let effects = [
            Effect::Read,
            Effect::Edit,
            Effect::File,
            Effect::Destructive,
        ];
        for (mode, want) in [
            (AskFirst, [Allow, Ask, Ask, Ask]),
            (MakeEdits, [Allow, Allow, Allow, Ask]),
            (DoEverything, [Allow, Allow, Allow, Allow]),
        ] {
            assert_eq!(effects.map(|e| decide(mode, false, e)), want, "{mode:?}");
            let plan = [Allow, Refuse, Refuse, Refuse];
            assert_eq!(effects.map(|e| decide(mode, true, e)), plan, "{mode:?}");
        }
    }
}
