//! What ngspice says, turned into what to do.

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub error: bool,
    pub text: String,
}

/// Replaced by what to do on this system.
const NO_ENGINE: &str = "ngspice was not found.";
/// Part of a message in lower case, and the advice for it. The first match wins.
const ADVICE: [(&str, bool, &str); 14] = [
    ("cannot start ngspice", true, NO_ENGINE),
    (
        "singular matrix",
        true,
        "A node has no DC path to ground, or voltage sources form a loop. Add a large resistor (for example 1G) from the node to ground, and a small one inside the loop.",
    ),
    (
        "timestep too small",
        true,
        "The transient run got stuck. Use a smaller step, give pulse sources a rise time above zero, or add a small resistance in series with capacitors and switches.",
    ),
    (
        "stepping failed",
        true,
        "No operating point was found. Check source polarities and part values, and make sure that every node has a DC path to ground.",
    ),
    (
        "no convergence",
        true,
        "No operating point was found. Check source polarities and part values, and make sure that every node has a DC path to ground.",
    ),
    (
        "iteration limit",
        true,
        "The solver did not settle. Use a smaller step, or check the values around diodes and transistors.",
    ),
    (
        "no dc path to ground",
        true,
        "A node has no DC path to ground. Add a large resistor (for example 1G) from it to ground.",
    ),
    (
        "unknown subckt",
        true,
        "A part uses a subcircuit that its model file does not define. Attach the right model to the part.",
    ),
    (
        "valid modelname",
        true,
        "A part names a model that does not exist. Attach a model to the part, or correct the name in its value.",
    ),
    (
        "find definition of model",
        true,
        "A part names a model that does not exist. Attach a model to the part, or correct the name in its value.",
    ),
    (
        "unknown parameter",
        true,
        "A value has a word ngspice does not know. Write values like 10k, 100n or SIN(0 1 1k).",
    ),
    (
        "undefined parameter",
        true,
        "A value uses a name that is not defined. Write the number instead.",
    ),
    (
        "has no value, dc 0 assumed",
        false,
        "A source has no DC value, so 0 was used. Give it one, for example DC 5.",
    ),
    (
        "no simulation model, skipped",
        false,
        "It was left out of the simulation. Attach a model to it to include it.",
    ),
];

const SOLVER: [&str; 6] = [
    "singular matrix",
    "timestep too small",
    "stepping failed",
    "no convergence",
    "iteration limit",
    "no dc path to ground",
];

/// Known messages with advice, each once. The caller keeps the raw text for everything else.
pub fn explain(log: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    // The simulator's own explanation names the parts; the general advice would only repeat it.
    let hint = log.lines().find_map(|l| l.trim().strip_prefix("hint: "));
    if let Some(text) = hint {
        out.push(Entry {
            error: true,
            text: text.into(),
        });
    }
    for line in log.lines().map(str::trim) {
        let low = line.to_lowercase();
        if hint.is_some() && SOLVER.iter().any(|k| low.contains(k)) {
            continue;
        }
        let Some((key, error, advice)) = ADVICE.iter().find(|a| low.contains(a.0)) else {
            // Written in small letters it is our own, and says something about the circuit.
            if let Some(text) = line.strip_prefix("warning: ") {
                let text = format!("{text}.");
                out.push(Entry { error: false, text });
            }
            continue;
        };
        let named = low.contains("check node") || !error;
        let line = line.trim_start_matches("warning: ");
        let text = if *advice == NO_ENGINE {
            format!("{NO_ENGINE} {}", cc_spice::install())
        } else if named {
            format!("{line}. {advice}")
        } else {
            (*advice).to_string()
        };
        // ngspice repeats itself while it retries.
        if !out
            .iter()
            .any(|e| e.text.contains(advice) && (*error || e.text == text))
        {
            out.push(Entry {
                error: *error,
                text,
            });
        }
        if *key == "cannot start ngspice" {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn known_messages_become_advice_once() {
        let log = "ngspice failed\nWarning: singular matrix:  check node out\n\
                   Warning: singular matrix:  check node out\nNote: Starting dynamic gmin stepping\n\
                   Warning: Dynamic gmin stepping failed\nwarning: J1 has no simulation model, skipped\n\
                   warning: J2 has no simulation model, skipped";
        let e = explain(log);
        assert_eq!(
            e.iter().map(|e| e.error).collect::<Vec<_>>(),
            [true, true, false, false]
        );
        assert!(e[0].text.contains("check node out") && e[0].text.contains("DC path"));
        assert!(e[3].text.starts_with("J2 has no"));
        // Our own warnings have no advice, and are shown all the same.
        let own = explain("Warning: something of ngspice\nwarning: Q1: a loose line");
        assert_eq!((own.len(), own[0].text.as_str()), (1, "Q1: a loose line."));
        let hinted = explain(&format!("ngspice failed\nhint: Look at Q1.\n{log}"));
        assert_eq!((hinted.len(), hinted[0].text.as_str()), (3, "Look at Q1."));
        assert!(explain("Doing analysis at TEMP = 27").is_empty());
        assert!(
            explain("Cannot start ngspice: No such file")[0]
                .text
                .contains("NGSPICE_PATH")
        );
    }
}
