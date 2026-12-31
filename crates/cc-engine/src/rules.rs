//! Design rules and net classes.
use crate::run::{Res, bad, missing, params};
use cc_model::*;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Arc;

params! {
    RuleSet { id: Option<RuleId>, name: String, scope: Scope, limits: Limits }
    RuleP { id: RuleId }
    ClassSet { id: Option<ClassId>, name: String, nets: Vec<NetName>, limits: Limits }
    ClassP { id: ClassId }
}
/// The trimmed name, if it is not empty and nobody else uses it.
pub fn free_name<'a>(
    field: &str,
    name: &str,
    mut taken: impl Iterator<Item = &'a str>,
) -> Res<String> {
    let name = name.trim();
    if name.is_empty() || name.chars().any(char::is_control) {
        return Err(bad(
            field,
            "Name must not be empty or contain control characters",
        ));
    }
    if taken.any(|n| n == name) {
        return Err(bad(
            field,
            format!("{name} is already in use; choose another name"),
        ));
    }
    Ok(name.into())
}
fn check_limits(l: &Limits) -> Res<()> {
    let no = |field: &str, message: &str| Err(bad(&format!("limits.{field}"), message));
    if l.clearance.is_some_and(|v| v.0 < 0) {
        return no("clearance", "Clearance must not be negative");
    }
    if l.width.is_some_and(|(a, b, c)| a.0 <= 0 || a > b || b > c) {
        return no(
            "width",
            "Width is [min, preferred, max]: above zero and in rising order",
        );
    }
    if l.via
        .is_some_and(|(size, drill)| drill.0 <= 0 || size <= drill)
    {
        return no(
            "via",
            "Via is [size, drill]: drill above zero and smaller than size",
        );
    }
    if l.annular.is_some_and(|v| v.0 < 0) {
        return no("annular", "Annular ring must not be negative");
    }
    if l.pair_gap.is_some_and(|v| v.0 <= 0) {
        return no("pair_gap", "Pair gap must be greater than zero");
    }
    if l.length.is_some_and(|(a, b)| a.0 < 0 || a > b) {
        return no(
            "length",
            "Length is [min, max]: not negative and in rising order",
        );
    }
    Ok(())
}
fn check_nets<'a>(field: &str, nets: impl IntoIterator<Item = &'a NetName>) -> Res<()> {
    let mut seen = BTreeSet::new();
    for n in nets {
        if n.0.trim().is_empty() {
            return Err(bad(field, "Net name must not be empty"));
        }
        if !seen.insert(n) {
            return Err(bad(field, format!("Net {} is listed twice", n.0)));
        }
    }
    Ok(())
}
pub fn set_rule(next: &mut Arc<Project>, q: RuleSet) -> Res<Value> {
    if q.id.is_some_and(|id| !next.rules.contains_key(&id)) {
        return Err(missing("rule"));
    }
    let others = next.rules.iter().filter(|(k, _)| Some(**k) != q.id);
    let name = free_name("name", &q.name, others.map(|(_, r)| r.name.as_str()))?;
    match &q.scope {
        Scope::All => {}
        Scope::Net(n) => check_nets("scope", [n])?,
        Scope::Pair(a, b) => check_nets("scope", [a, b])?,
        Scope::Area(ring) => {
            if ring.iter().collect::<BTreeSet<_>>().len() < 3 {
                return Err(bad(
                    "scope",
                    "An area needs at least three different points",
                ));
            }
        }
    }
    check_limits(&q.limits)?;
    // The default id is 0, not a new one.
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(RuleId::new);
    let rule = Rule {
        name,
        scope: q.scope,
        limits: q.limits,
    };
    Arc::make_mut(next).rules.insert(id, rule);
    Ok(json!({"id": id}))
}
pub fn set_class(next: &mut Arc<Project>, q: ClassSet) -> Res<Value> {
    if q.id.is_some_and(|id| !next.classes.contains_key(&id)) {
        return Err(missing("net class"));
    }
    let others = next.classes.iter().filter(|(k, _)| Some(**k) != q.id);
    let name = free_name("name", &q.name, others.map(|(_, c)| c.name.as_str()))?;
    check_nets("nets", &q.nets)?;
    check_limits(&q.limits)?;
    // The default id is 0, not a new one.
    #[allow(clippy::unwrap_or_default)]
    let id = q.id.unwrap_or_else(ClassId::new);
    let class = NetClass {
        name,
        nets: q.nets,
        limits: q.limits,
    };
    Arc::make_mut(next).classes.insert(id, class);
    Ok(json!({"id": id}))
}
