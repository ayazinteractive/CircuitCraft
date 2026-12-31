//! The tour of the first start and the news after an update.
use super::*;

/// The example that the tour walks through, a finished board.
const BOARD: usize = 2;
/// Workspace, title and text of each step. "{id}" is the key of that command.
const STEPS: [(usize, &str, &str); 4] = [
    (
        0,
        "The schematic",
        "Everything starts here. {schematic.place} searches a part, {schematic.wire} draws a wire. Properties of what you select are at the right.",
    ),
    (
        1,
        "The board",
        "{board.update_from_schematic} brings the parts and nets of the schematic here. Drag the parts, then route by hand with {route.track} or choose Autoroute.",
    ),
    (
        2,
        "Simulation",
        "Run shows voltages and currents of the same schematic. Click a net to see its curve.",
    ),
    (
        3,
        "The board in 3D",
        "Turn it with the mouse. {app.search} finds every command, part and net from anywhere.",
    ),
];
/// "## version" and its lines, the newest first.
const NEWS: &str = include_str!("news.txt");
const VERSION: &str = env!("CARGO_PKG_VERSION");

impl App {
    /// Once, after the window opened. `fresh`: the program has never run here.
    pub fn welcome(&mut self, fresh: bool) {
        let seen = std::mem::replace(&mut self.s.prefs.news, VERSION.into());
        if fresh {
            self.start_tour();
        } else if seen != VERSION {
            let home = matches!(self.window, Some(Window::Start(_)));
            self.window = Some(Window::News(news(&seen), home));
        }
    }
    /// Opens the example, which nothing may be lost for.
    pub fn start_tour(&mut self) -> bool {
        let done = self.open_example(BOARD);
        if done {
            // It may have started over the start page.
            self.window = None;
            self.tour = Some(0);
            self.workspace = STEPS[0].0;
        }
        done
    }
    pub fn show_tour(&mut self, ctx: &egui::Context) {
        let Some((at, step)) = self.tour.and_then(|i| Some((i, STEPS.get(i)?))) else {
            self.tour = None;
            return;
        };
        if self.window.is_some() || self.palette.is_some() {
            return;
        }
        let text = with_keys(&self.s.prefs, step.2);
        match cc_ui::shell::step(ctx, step.1, &text, at, STEPS.len()) {
            Some(true) => {
                self.tour = Some(at + 1);
                if let Some(next) = STEPS.get(at + 1) {
                    (self.workspace, self.tab) = (next.0, 0);
                }
                ctx.request_repaint();
            }
            Some(false) => self.tour = None,
            None => {}
        }
    }
}
fn with_keys(p: &prefs::Prefs, text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('{') {
        let (id, end) = after.split_once('}').unwrap_or((after, ""));
        let key = p.key_text(id);
        out += before;
        if key.is_empty() {
            // Without a key its name says what to look for.
            out += prefs::ids().find(|x| x.0 == id).map_or(id, |x| x.1);
        } else {
            out += &cc_ui::shell::keycap(&key);
        }
        rest = end;
    }
    out + rest
}
/// What came after the version `seen`; everything if it is not known.
pub fn news(seen: &str) -> Vec<String> {
    let new = NEWS
        .lines()
        .take_while(|l| l.strip_prefix("## ") != Some(seen));
    new.filter(|l| !l.is_empty()).map(str::to_string).collect()
}
pub fn show_news(ctx: &egui::Context, lines: &[String]) -> bool {
    cc_ui::shell::window(ctx, "info", t("What's new"), 560.0, |ui| {
        for l in lines {
            match l.strip_prefix("## ") {
                Some(v) => forms::heading(ui, &format!("Version {v}")),
                None => _ = ui.add(egui::Label::new(l.replacen("- ", "•  ", 1)).wrap()),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::super::drive::User;
    use super::*;
    #[test]
    fn the_first_start_has_a_tour_and_an_update_has_news() {
        let mut u = User::new(cc_model::samples::divider());
        u.app.command("app.home");
        u.app.welcome(true);
        for (i, s) in STEPS.iter().enumerate() {
            u.wait(0.3);
            u.see(s.1);
            u.shot("tour");
            assert_eq!(u.app.workspace, s.0);
            u.click_text(if i + 1 < STEPS.len() { "Next" } else { "Done" });
        }
        u.wait(0.2);
        assert!(u.app.tour.is_none() && u.app.window.is_none() && !u.app.s.dirty());
        // The same version again says nothing.
        u.app.welcome(false);
        assert!(u.app.window.is_none());
        u.app.s.prefs.news = "0.0.9".into();
        u.app.command("app.home");
        u.app.welcome(false);
        u.wait(0.3);
        u.shot("news");
        u.see(&format!("Version {VERSION}"));
        u.press(egui::Key::Escape);
        assert!(matches!(u.app.window, Some(Window::Start(_))));
        // It can be skipped.
        u.app.command("app.tour");
        u.wait(0.3);
        u.click_text("Skip the tour");
        u.wait(0.2);
        assert!(u.app.tour.is_none());
    }
    #[test]
    fn the_news_name_this_version_and_the_steps_name_real_commands() {
        assert!(
            NEWS.starts_with(&format!("## {VERSION}\n")),
            "add this version to news.txt"
        );
        assert!(news(VERSION).is_empty() && !news("").is_empty());
        for (_, _, text) in STEPS {
            for id in text.split('{').skip(1).filter_map(|x| x.split_once('}')) {
                assert!(prefs::ids().any(|x| x.0 == id.0), "{}", id.0);
            }
            assert!(!with_keys(&prefs::Prefs::default(), text).contains('{'));
        }
    }
}
