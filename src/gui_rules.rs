//! Rules tab of the desktop app: the smart rules and their tags, as
//! `kget --rules` shows and changes them.
//!
//! Everything lives in `config.json` (`rules`, `rules_enabled`,
//! `builtin_rules`), the file the command line, the daemon and the other
//! frontends read. A rule from the form goes through
//! [`kget::rules::parse_rule_spec`], the parser of `kget --rules add
//! key=value...`, so both accept the same values, and is checked like
//! [`kget::rules::add_rule`] checks it. Each change is written at once with
//! [`kget::Config::set_value`], which keeps settings this app does not know.

use eframe::egui;
use kget::Config;
use kget::rules::{self, Rule};

use super::Colors;

/// `extract` of a rule: not set, yes or no.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Extract {
    #[default]
    Unset,
    Yes,
    No,
}

/// The rule form as typed; lists are comma-separated, sizes like `100MB`.
#[derive(Debug, Clone, PartialEq)]
struct RuleForm {
    /// Index in `rules` of the rule being edited; `None` = a new rule
    editing: Option<usize>,
    name: String,
    enabled: bool,
    domains: String,
    extensions: String,
    categories: String,
    protocols: String,
    mime: String,
    url_glob: String,
    url_regex: String,
    min_size: String,
    max_size: String,
    folder: String,
    tags: String,
    extract: Extract,
    require_checksum: bool,
    connections: String,
    speed_limit: String,
    /// The command run after the download, as one line: the program and its
    /// arguments, split like `kget --rules add run=...` splits them
    run: String,
    /// Its time limit in seconds; empty = the default (600)
    run_timeout: String,
}

impl Default for RuleForm {
    fn default() -> Self {
        Self {
            editing: None,
            name: String::new(),
            enabled: true,
            domains: String::new(),
            extensions: String::new(),
            categories: String::new(),
            protocols: String::new(),
            mime: String::new(),
            url_glob: String::new(),
            url_regex: String::new(),
            min_size: String::new(),
            max_size: String::new(),
            folder: String::new(),
            tags: String::new(),
            extract: Extract::Unset,
            require_checksum: false,
            connections: String::new(),
            speed_limit: String::new(),
            run: String::new(),
            run_timeout: String::new(),
        }
    }
}

impl RuleForm {
    fn of(index: usize, rule: &Rule) -> Self {
        let m = &rule.when;
        let a = &rule.action;
        let num = |n: Option<u64>| n.map(|n| n.to_string()).unwrap_or_default();
        Self {
            editing: Some(index),
            name: rule.name.clone(),
            enabled: rule.enabled,
            domains: m.domains.join(", "),
            extensions: m.extensions.join(", "),
            categories: m.categories.join(", "),
            protocols: m.protocols.join(", "),
            mime: m.mime.join(", "),
            url_glob: m.url_glob.clone().unwrap_or_default(),
            url_regex: m.url_regex.clone().unwrap_or_default(),
            min_size: num(m.min_size),
            max_size: num(m.max_size),
            folder: a.folder.clone().unwrap_or_default(),
            tags: a.tags.join(", "),
            extract: match a.extract {
                None => Extract::Unset,
                Some(true) => Extract::Yes,
                Some(false) => Extract::No,
            },
            require_checksum: a.require_checksum,
            connections: a.connections.map(|n| n.to_string()).unwrap_or_default(),
            speed_limit: num(a.speed_limit),
            run: command_line(&a.run),
            run_timeout: num(a.run_timeout),
        }
    }

    /// The rule, read by the parser of `kget --rules add key=value...`.
    fn to_rule(&self) -> Result<Rule, String> {
        let mut items = vec![format!("name={}", self.name.trim())];
        let fields = [
            ("domains", &self.domains),
            ("ext", &self.extensions),
            ("category", &self.categories),
            ("protocol", &self.protocols),
            ("mime", &self.mime),
            ("glob", &self.url_glob),
            ("regex", &self.url_regex),
            ("min-size", &self.min_size),
            ("max-size", &self.max_size),
            ("folder", &self.folder),
            ("tags", &self.tags),
            ("connections", &self.connections),
            ("limit", &self.speed_limit),
            ("run", &self.run),
            ("run-timeout", &self.run_timeout),
        ];
        for (key, value) in fields {
            if !value.trim().is_empty() {
                items.push(format!("{key}={}", value.trim()));
            }
        }
        match self.extract {
            Extract::Unset => {}
            Extract::Yes => items.push("extract=true".into()),
            Extract::No => items.push("extract=false".into()),
        }
        if self.require_checksum {
            items.push("checksum=true".into());
        }
        items.push(format!("enabled={}", self.enabled));
        let items: Vec<&str> = items.iter().map(String::as_str).collect();
        let (rule, _) = rules::parse_rule_spec(&items).map_err(|e| e.to_string())?;
        // What `kget --rules add` checks, the command included.
        rule.validate()?;
        Ok(rule)
    }
}

/// A `run` list as one line that splits back into the same list: an
/// argument is quoted only when it needs it, so `{path}` stays readable.
fn command_line(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            let plain = !a.is_empty()
                && !a
                    .chars()
                    .any(|ch| ch.is_whitespace() || "'\"\\$`#;&|<>()*?![]~".contains(ch));
            if plain {
                a.clone()
            } else if !a.contains('\'') {
                // Everything inside single quotes is kept as it is.
                format!("'{a}'")
            } else {
                shlex::try_quote(a)
                    .map(|q| q.into_owned())
                    .unwrap_or_else(|_| a.clone())
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The program and arguments a `run` line stands for, as the form shows
/// them under the field.
fn command_preview(line: &str) -> Result<Vec<String>, String> {
    shlex::split(line).ok_or_else(|| "unbalanced quotes".to_string())
}

/// Outside quotes a backslash escapes the next character, so an unquoted
/// Windows path (`C:\Tools\scan.exe`) loses its backslashes: say so when
/// the line has a backslash outside quotes.
fn backslash_warning(line: &str) -> Option<&'static str> {
    let (mut single, mut double, mut chars) = (false, false, line.chars());
    while let Some(ch) = chars.next() {
        match ch {
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            // Inside double quotes it escapes the next character.
            '\\' if double => {
                chars.next();
            }
            '\\' if !single => {
                return Some(r"Backslashes need single quotes: 'C:\Tools\scan.exe' {path}");
            }
            _ => {}
        }
    }
    None
}

/// Example in the empty Run field.
const RUN_HINT: &str = if cfg!(windows) {
    r"'C:\Tools\scan.exe' {path}"
} else {
    "notify-send Downloaded {path}"
};

/// `rules` with `rule` added at the end or put in place of the one being
/// edited, checked like `kget --rules add` checks a rule.
fn with_rule(current: &[Rule], editing: Option<usize>, rule: Rule) -> Result<Vec<Rule>, String> {
    match editing {
        None => {
            let mut config = Config {
                rules: current.to_vec(),
                ..Default::default()
            };
            rules::add_rule(&mut config, rule, None).map_err(|e| e.to_string())?;
            Ok(config.rules)
        }
        Some(i) => {
            rule.validate()?;
            if rule.is_builtin() {
                return Err("rule names starting with 'builtin:' are reserved".into());
            }
            if current
                .iter()
                .enumerate()
                .any(|(j, r)| j != i && r.name.eq_ignore_ascii_case(&rule.name))
            {
                return Err(format!("a rule named '{}' already exists", rule.name));
            }
            let mut rules = current.to_vec();
            *rules.get_mut(i).ok_or("that rule is gone")? = rule;
            Ok(rules)
        }
    }
}

/// `rules` with rule `i` one place up or down (the first match wins).
fn moved(current: &[Rule], i: usize, up: bool) -> Vec<Rule> {
    let mut rules = current.to_vec();
    let j = if up { i.checked_sub(1) } else { Some(i + 1) };
    if let Some(j) = j.filter(|j| *j < rules.len()) {
        rules.swap(i, j);
    }
    rules
}

/// A change to write to `config.json`.
enum Change {
    Rules(Vec<Rule>),
    Organizing(bool),
    Builtins(bool),
}

impl Change {
    fn write(&self) -> Result<(), String> {
        let (key, value) = match self {
            Change::Rules(rules) => (
                "rules",
                serde_json::to_value(rules).map_err(|e| e.to_string())?,
            ),
            Change::Organizing(on) => ("rules_enabled", (*on).into()),
            Change::Builtins(on) => ("builtin_rules", (*on).into()),
        };
        Config::set_value(&[key], value).map_err(|e| e.to_string())
    }
}

/// State of the Rules tab.
pub(super) struct RulesView {
    /// `config.json` as last read; `Err` when it cannot be read
    config: Option<Result<Config, String>>,
    form: Option<RuleForm>,
    form_error: Option<String>,
    /// Result of the last write
    notice: Option<(bool, String)>,
    test_url: String,
    test_output: Option<String>,
}

impl RulesView {
    pub fn new() -> Self {
        Self {
            config: None,
            form: None,
            form_error: None,
            notice: None,
            test_url: String::new(),
            test_output: None,
        }
    }

    /// Read `config.json` again next time (another process may change it).
    pub fn invalidate(&mut self) {
        self.config = None;
    }

    /// Number of rules of the user, for the sidebar.
    pub fn count(&mut self) -> usize {
        self.config()
            .ok()
            .map(|config| config.rules.len())
            .unwrap_or(0)
    }

    fn config(&mut self) -> Result<&Config, String> {
        let loaded = self
            .config
            .get_or_insert_with(|| Config::load().map_err(|e| e.to_string()));
        match loaded {
            Ok(config) => Ok(config),
            Err(e) => Err(e.clone()),
        }
    }

    /// Write `change`; on success the file is read again.
    ///
    /// A change to the rules writes the whole list as this tab shows it.
    /// If `config.json` has other rules now (`kget --rules add` in a
    /// terminal, another window), writing would drop them: the change is
    /// refused and the tab shows the rules as they are.
    fn apply(&mut self, change: Change, done: &str) -> bool {
        if matches!(change, Change::Rules(_)) {
            let shown = self.config().ok().map(|c| c.rules.clone());
            match Config::load() {
                Ok(now) if Some(&now.rules) != shown.as_ref() => {
                    self.config = Some(Ok(now));
                    self.notice = Some((
                        false,
                        "The rules changed outside KGet; reloaded them. Make your change again."
                            .into(),
                    ));
                    return false;
                }
                Ok(_) => {}
                Err(e) => {
                    self.notice = Some((false, format!("Not saved: {e}")));
                    return false;
                }
            }
        }
        match change.write() {
            Ok(()) => {
                self.config = None;
                self.notice = Some((true, done.to_string()));
                true
            }
            Err(e) => {
                self.notice = Some((false, format!("Not saved: {e}")));
                false
            }
        }
    }

    /// Draw the tab. Returns `true` when `config.json` changed.
    pub fn show(&mut self, ui: &mut egui::Ui, c: &Colors, daemon: bool) -> bool {
        let config = match self.config() {
            Ok(config) => config.clone(),
            Err(e) => {
                ui.label(
                    egui::RichText::new(format!("Cannot read config.json: {e}")).color(c.error),
                );
                ui.label("Fix the file (or run `kget --config`) and open this tab again.");
                return false;
            }
        };
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Smart rules")
                    .size(18.0)
                    .strong()
                    .color(c.text_primary),
            );
            ui.add_space(12.0);
            let mut on = config.rules_enabled;
            if ui
                .checkbox(&mut on, "Organize downloads")
                .on_hover_text("kget --rules enable / disable")
                .changed()
            {
                let done = if on {
                    "Organizing enabled."
                } else {
                    "Organizing disabled."
                };
                changed |= self.apply(Change::Organizing(on), done);
            }
            let mut builtins = config.builtin_rules;
            if ui
                .checkbox(&mut builtins, "Built-in rules")
                .on_hover_text("kget --rules enable / disable builtins")
                .changed()
            {
                let done = if builtins {
                    "Built-in rules enabled."
                } else {
                    "Built-in rules disabled."
                };
                changed |= self.apply(Change::Builtins(builtins), done);
            }
        });
        ui.label(
            egui::RichText::new(
                "Rules are tried in order and the first match wins; built-in rules come last. \
                 A matching rule picks the folder and adds its tags to the history.",
            )
            .size(11.0)
            .color(c.text_muted),
        );
        if daemon {
            ui.label(
                egui::RichText::new(
                    "Downloads run in the KGet daemon: saved changes apply to the downloads \
                     it starts next.",
                )
                .size(11.0)
                .color(c.text_muted),
            );
        }
        if let Some((ok, text)) = &self.notice {
            let color = if *ok { c.success } else { c.error };
            ui.label(egui::RichText::new(text).size(11.0).color(color));
        }
        ui.add_space(8.0);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                changed |= self.rule_list(ui, c, &config);
                ui.add_space(10.0);
                if self.form.is_some() {
                    changed |= self.rule_form(ui, c, &config);
                } else if ui.button("Add Rule").clicked() {
                    self.form = Some(RuleForm::default());
                    self.form_error = None;
                }
                ui.add_space(14.0);
                self.test_box(ui, c, &config);
            });
        changed
    }

    fn rule_list(&mut self, ui: &mut egui::Ui, c: &Colors, config: &Config) -> bool {
        let mut change = None;
        let n = config.rules.len();
        if n == 0 {
            ui.label(egui::RichText::new("No rules of your own yet.").color(c.text_muted));
        }
        for (i, rule) in config.rules.iter().enumerate() {
            card(ui, c, |ui| {
                ui.horizontal(|ui| {
                    let mut enabled = rule.enabled;
                    if ui
                        .checkbox(&mut enabled, "")
                        .on_hover_text("Enabled")
                        .changed()
                    {
                        let mut rules = config.rules.clone();
                        rules[i].enabled = enabled;
                        let verb = if enabled { "enabled" } else { "disabled" };
                        change = Some((
                            Change::Rules(rules),
                            format!("Rule '{}' {verb}.", rule.name),
                        ));
                    }
                    let color = if rule.enabled {
                        c.text_primary
                    } else {
                        c.text_muted
                    };
                    ui.label(
                        egui::RichText::new(format!("#{} {}", i + 1, rule.name))
                            .strong()
                            .color(color),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Delete").clicked() {
                            let mut rules = config.rules.clone();
                            rules.remove(i);
                            change = Some((
                                Change::Rules(rules),
                                format!("Removed rule '{}'.", rule.name),
                            ));
                        }
                        if ui.small_button("Edit").clicked() {
                            self.form = Some(RuleForm::of(i, rule));
                            self.form_error = None;
                        }
                        if ui
                            .add_enabled(i + 1 < n, egui::Button::new("Down").small())
                            .clicked()
                        {
                            change = Some((
                                Change::Rules(moved(&config.rules, i, false)),
                                format!("Moved rule '{}'.", rule.name),
                            ));
                        }
                        if ui
                            .add_enabled(i > 0, egui::Button::new("Up").small())
                            .clicked()
                        {
                            change = Some((
                                Change::Rules(moved(&config.rules, i, true)),
                                format!("Moved rule '{}'.", rule.name),
                            ));
                        }
                    });
                });
                describe(ui, c, rule);
            });
        }
        // Built-ins: read-only, like `kget --rules list` shows them.
        ui.add_space(6.0);
        let label = if config.builtin_rules {
            "Built-in rules (after yours)"
        } else {
            "Built-in rules (disabled)"
        };
        egui::CollapsingHeader::new(label)
            .id_salt("builtin_rules")
            .show(ui, |ui| {
                for rule in rules::builtin_rules() {
                    card(ui, c, |ui| {
                        ui.label(egui::RichText::new(&rule.name).color(c.text_muted));
                        describe(ui, c, &rule);
                    });
                }
            });
        match change {
            Some((change, done)) => self.apply(change, &done),
            None => false,
        }
    }

    fn rule_form(&mut self, ui: &mut egui::Ui, c: &Colors, config: &Config) -> bool {
        let Some(form) = &mut self.form else {
            return false;
        };
        let title = match form.editing {
            Some(i) => format!("Edit rule #{}", i + 1),
            None => "New rule".to_string(),
        };
        let mut save = false;
        let mut close = false;
        card(ui, c, |ui| {
            ui.label(egui::RichText::new(title).strong().color(c.text_primary));
            ui.add_space(4.0);
            egui::Grid::new("rule_form")
                .num_columns(2)
                .spacing([10.0, 4.0])
                .show(ui, |ui| {
                    let row = |ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str| {
                        ui.label(egui::RichText::new(label).size(12.0).color(c.text_muted));
                        ui.add(
                            egui::TextEdit::singleline(value)
                                .hint_text(hint)
                                .desired_width(320.0),
                        );
                        ui.end_row();
                    };
                    row(ui, "Name", &mut form.name, "Linux ISOs");
                    ui.label(egui::RichText::new("When").strong());
                    ui.end_row();
                    row(ui, "Domains", &mut form.domains, "ubuntu.com, debian.org");
                    row(ui, "Extensions", &mut form.extensions, "iso, tar.gz");
                    row(
                        ui,
                        "Categories",
                        &mut form.categories,
                        &rules::CATEGORIES.join(", "),
                    );
                    row(ui, "Protocols", &mut form.protocols, "http, ftp, torrent");
                    row(ui, "MIME types", &mut form.mime, "video/*, application/pdf");
                    row(ui, "URL glob", &mut form.url_glob, "*://cdn.example.com/*");
                    row(ui, "URL regex", &mut form.url_regex, "/releases/");
                    row(ui, "Min size", &mut form.min_size, "100MB");
                    row(ui, "Max size", &mut form.max_size, "2GB");
                    ui.label(egui::RichText::new("Then").strong());
                    ui.end_row();
                    row(ui, "Folder", &mut form.folder, "ISOs/{domain}/{date:%Y-%m}");
                    row(ui, "Tags", &mut form.tags, "linux, iso");
                    row(ui, "Connections", &mut form.connections, "1-32");
                    row(ui, "Speed limit", &mut form.speed_limit, "2MB (per second)");
                    row(ui, "Run", &mut form.run, RUN_HINT);
                    if !form.run.trim().is_empty() {
                        ui.label("");
                        let (text, color) = match command_preview(&form.run) {
                            Ok(argv) => (
                                argv.iter()
                                    .enumerate()
                                    .map(|(i, a)| {
                                        if i == 0 {
                                            format!("program: {a}")
                                        } else {
                                            format!("[{a}]")
                                        }
                                    })
                                    .collect::<Vec<_>>()
                                    .join("  "),
                                c.text_muted,
                            ),
                            Err(e) => (e, c.error),
                        };
                        ui.label(egui::RichText::new(text).size(11.0).color(color));
                        ui.end_row();
                        if let Some(warning) = backslash_warning(&form.run) {
                            ui.label("");
                            ui.label(egui::RichText::new(warning).size(11.0).color(c.warning));
                            ui.end_row();
                        }
                    }
                    row(ui, "Run time limit", &mut form.run_timeout, "600 (seconds)");
                    ui.label(
                        egui::RichText::new("Extract")
                            .size(12.0)
                            .color(c.text_muted),
                    );
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut form.extract, Extract::Unset, "As configured");
                        ui.radio_value(&mut form.extract, Extract::Yes, "Yes");
                        ui.radio_value(&mut form.extract, Extract::No, "No");
                    });
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut form.require_checksum, "Refuse without a checksum");
                    ui.end_row();
                    ui.label("");
                    ui.checkbox(&mut form.enabled, "Enabled");
                    ui.end_row();
                });
            ui.label(
                egui::RichText::new(
                    "Folder templates may use {category}, {domain}, {ext}, {protocol} and \
                     {date:%Y-%m}; folders stay inside the download folder. Run starts a \
                     program once the file is saved, without a shell, with {path}, {name}, \
                     {url} and {size} in its arguments; if it fails, the download still \
                     counts as done.",
                )
                .size(11.0)
                .color(c.text_muted),
            );
            if let Some(e) = &self.form_error {
                ui.label(egui::RichText::new(e).size(12.0).color(c.error));
            }
            ui.horizontal(|ui| {
                save = ui.button("Save Rule").clicked();
                close = ui.button("Cancel").clicked();
            });
        });
        if close {
            self.form = None;
            self.form_error = None;
            return false;
        }
        if !save {
            return false;
        }
        let Some(form) = self.form.clone() else {
            return false;
        };
        let result = form
            .to_rule()
            .and_then(|rule| with_rule(&config.rules, form.editing, rule));
        match result {
            Ok(rules) => {
                let done = format!("Saved rule '{}'.", form.name.trim());
                let saved = self.apply(Change::Rules(rules), &done);
                if saved {
                    self.form = None;
                    self.form_error = None;
                }
                saved
            }
            Err(e) => {
                self.form_error = Some(e);
                false
            }
        }
    }

    fn test_box(&mut self, ui: &mut egui::Ui, c: &Colors, config: &Config) {
        ui.label(
            egui::RichText::new("Test a URL")
                .strong()
                .color(c.text_primary),
        );
        ui.label(
            egui::RichText::new(
                "Which rule matches and where the file would go, like kget --rules test \
                 (without asking the server for its size or type).",
            )
            .size(11.0)
            .color(c.text_muted),
        );
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(&mut self.test_url)
                    .hint_text("https://example.com/file.iso")
                    .desired_width(ui.available_width() - 70.0),
            );
            let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button("Test").clicked() || enter) && !self.test_url.trim().is_empty() {
                self.test_output = Some(
                    rules::test_text(config, self.test_url.trim(), false)
                        .unwrap_or_else(|e| format!("Error: {e}")),
                );
            }
        });
        if let Some(out) = &self.test_output {
            ui.add_space(4.0);
            ui.label(egui::RichText::new(out).monospace().size(12.0));
        }
    }
}

/// The action as `kget --rules list` says it, without its arrow: egui's fonts
/// do not have one.
fn action_text(rule: &Rule) -> String {
    let action = rule.describe_action();
    match action.strip_prefix("→ ") {
        Some(rest) => format!("folder={rest}"),
        None => action,
    }
}

fn describe(ui: &mut egui::Ui, c: &Colors, rule: &Rule) {
    ui.label(
        egui::RichText::new(format!("When: {}", rule.describe_match()))
            .size(11.0)
            .color(c.text_secondary),
    );
    let action = action_text(rule);
    if !action.is_empty() {
        ui.label(
            egui::RichText::new(format!("Then: {action}"))
                .size(11.0)
                .color(c.text_secondary),
        );
    }
}

fn card(ui: &mut egui::Ui, c: &Colors, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(c.card)
        .corner_radius(8.0)
        .stroke(egui::Stroke::new(0.5_f32, c.border))
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
    ui.add_space(6.0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(name: &str) -> Rule {
        Rule {
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn the_action_has_only_characters_that_egui_draws() {
        let mut rule = rule("ISOs");
        rule.action.folder = Some("ISOs/{domain}".into());
        rule.action.tags = vec!["linux".into(), "iso".into()];
        let text = action_text(&rule);
        assert_eq!(text, "folder=ISOs/{domain} tags=linux,iso");
        assert!(text.is_ascii(), "{text}");
        rule.action.folder = None;
        assert_eq!(action_text(&rule), "tags=linux,iso");
    }

    /// Editing a rule in the app keeps its `run` command (KGE-103 review).
    #[test]
    fn editing_a_rule_keeps_its_command() {
        let mut original = rule("Notify");
        original.when.extensions = vec!["iso".into()];
        original.action.run = vec!["notify".into(), "--file".into(), "{path}".into()];
        original.action.run_timeout = Some(30);
        let mut form = RuleForm::of(0, &original);
        assert_eq!(form.run, "notify --file {path}");
        assert_eq!(form.run_timeout, "30");
        form.folder = "ISOs".into();
        let edited = form.to_rule().unwrap();
        assert_eq!(edited.action.run, original.action.run);
        assert_eq!(edited.action.run_timeout, Some(30));
        assert_eq!(edited.action.folder.as_deref(), Some("ISOs"));
        let rules = with_rule(&[original], Some(0), edited).unwrap();
        assert_eq!(rules[0].action.run.len(), 3);
    }

    #[test]
    fn the_run_line_splits_back_into_the_same_list() {
        let lists: [&[&str]; 4] = [
            &["notify-send", "Downloaded", "{name}"],
            &["/opt/my tools/scan", "--file", "{path}", "it's", ""],
            &["sh", "-c", "echo $HOME; ls | wc"],
            &["C:\\Tools\\scan.exe", "{path}"],
        ];
        for list in lists {
            let argv: Vec<String> = list.iter().map(|a| a.to_string()).collect();
            let line = command_line(&argv);
            assert_eq!(command_preview(&line).unwrap(), argv, "{line}");
        }
        assert_eq!(
            command_line(&["notify".into(), "{path}".into()]),
            "notify {path}"
        );
        assert!(command_preview("notify \"open").is_err());
    }

    #[test]
    fn an_unquoted_windows_path_is_pointed_out() {
        let warn = backslash_warning;
        // Unquoted, the backslashes are gone: C:Toolsscan.exe.
        assert_eq!(
            command_preview(r"C:\Tools\scan.exe {path}").unwrap()[0],
            "C:Toolsscan.exe"
        );
        assert!(warn(r"C:\Tools\scan.exe {path}").is_some());
        assert!(warn(r#""C:\Tools\scan.exe" {path}"#).is_none());
        assert!(warn(r"'C:\Tools\scan.exe' {path}").is_none());
        assert!(warn("notify-send Downloaded {path}").is_none());
        // A saved Windows path comes back quoted, without a warning.
        let saved = command_line(&[r"C:\Tools\scan.exe".into(), "{path}".into()]);
        assert_eq!(saved, r"'C:\Tools\scan.exe' {path}");
        assert!(warn(&saved).is_none(), "{saved}");
        assert!(warn(r#""a \" b" c\d"#).is_some());
        assert!(warn(r#""a \" b" 'c\d'"#).is_none());
        // Double quotes still treat a backslash as an escape: single quotes
        // keep a UNC path whole.
        assert_eq!(
            command_preview(r"'\\server\share\scan.exe' {path}").unwrap()[0],
            r"\\server\share\scan.exe"
        );
        assert_eq!(
            command_preview(r#""\\server\share\scan.exe" {path}"#).unwrap()[0],
            r"\server\share\scan.exe"
        );
    }

    #[test]
    fn the_run_fields_are_checked_like_the_engine() {
        let form = |run: &str, timeout: &str| RuleForm {
            name: "Notify".into(),
            extensions: "iso".into(),
            run: run.into(),
            run_timeout: timeout.into(),
            ..Default::default()
        };
        let rule = form("notify-send \"Downloaded\" {name}", "30")
            .to_rule()
            .unwrap();
        assert_eq!(rule.action.run, ["notify-send", "Downloaded", "{name}"]);
        assert_eq!(rule.action.run_timeout, Some(30));
        let plain = form("", "").to_rule().unwrap();
        assert!(plain.action.run.is_empty() && plain.action.run_timeout.is_none());

        for (run, timeout, says) in [
            ("notify {file}", "", "unknown placeholder"),
            ("{path} --x", "", "cannot be a placeholder"),
            ("notify {path}", "0", "run_timeout"),
            ("notify {path}", "3601", "run_timeout"),
            ("notify {path}", "soon", "run-timeout"),
            ("", "30", "needs a program"),
            ("notify \"open", "", "unbalanced"),
        ] {
            let e = form(run, timeout).to_rule().unwrap_err();
            assert!(e.contains(says), "{run:?} {timeout:?}: {e}");
        }
    }

    #[test]
    fn the_form_is_read_like_rules_add() {
        let form = RuleForm {
            name: "Linux ISOs".into(),
            domains: "ubuntu.com, debian.org".into(),
            extensions: ".ISO".into(),
            min_size: "100MB".into(),
            folder: "ISOs/{domain}".into(),
            tags: "Linux, iso".into(),
            extract: Extract::No,
            require_checksum: true,
            connections: "8".into(),
            ..Default::default()
        };
        let from_form = form.to_rule().unwrap();
        let (from_cli, _) = rules::parse_rule_spec(&[
            "name=Linux ISOs",
            "domain=ubuntu.com,debian.org",
            "ext=.ISO",
            "min-size=100MB",
            "folder=ISOs/{domain}",
            "tag=Linux,iso",
            "extract=false",
            "checksum=true",
            "connections=8",
        ])
        .unwrap();
        assert_eq!(from_form, from_cli);
        assert_eq!(from_form.action.tags, vec!["linux", "iso"]);
        assert_eq!(from_form.when.extensions, vec!["iso"]);

        // Editing shows the rule and saves it unchanged.
        assert_eq!(RuleForm::of(0, &from_form).to_rule().unwrap(), from_form);

        // The CLI's checks apply.
        let bad = RuleForm {
            name: "x".into(),
            folder: "../out".into(),
            ..Default::default()
        };
        assert!(bad.to_rule().is_err());
        let bad = RuleForm {
            name: "x".into(),
            min_size: "lots".into(),
            ..Default::default()
        };
        assert!(bad.to_rule().is_err());
    }

    #[test]
    fn the_tab_writes_config_json_and_keeps_other_settings() {
        let _lock = super::super::TEST_CONFIG_DIR
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        kget::config::set_config_dir_override(Some(dir.path().to_path_buf()));
        let path = Config::path().unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // A setting this app does not know stays in the file.
        std::fs::write(&path, r#"{"future_setting": 7, "rules_enabled": false}"#).unwrap();

        let mut view = RulesView::new();
        assert_eq!(view.count(), 0);
        let isos = RuleForm {
            name: "ISOs".into(),
            extensions: "iso".into(),
            folder: "ISOs".into(),
            tags: "linux".into(),
            ..Default::default()
        }
        .to_rule()
        .unwrap();
        let rules = with_rule(&[], None, isos).unwrap();
        assert!(view.apply(Change::Rules(rules), "Saved."));
        assert!(view.apply(Change::Organizing(true), "On."));
        assert_eq!(view.count(), 1);

        // What `kget --rules list` and the daemon read.
        let config = Config::load().unwrap();
        assert!(config.rules_enabled);
        assert_eq!(config.rules[0].action.tags, vec!["linux"]);
        let raw: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["future_setting"], 7);
        let test = rules::test_text(&config, "https://example.com/x.iso", false).unwrap();
        assert!(test.contains("Rule:      ISOs (#1)"), "{test}");

        // The tab draws without a window (list, built-ins, form, test box).
        view.form = Some(RuleForm::of(0, &config.rules[0]));
        view.test_output = Some(test);
        let ctx = egui::Context::default();
        let c = Colors::for_mode(false);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(!view.show(ui, &c, true));
            });
        });

        // A rule added from a terminal while the tab is open is not lost:
        // the tab's next change to the rules is refused and it reloads.
        let mut outside = Config::load().unwrap();
        rules::add_rule(&mut outside, rule("From CLI"), None).unwrap();
        Config::set_value(&["rules"], serde_json::to_value(&outside.rules).unwrap()).unwrap();
        let shown = view.config().unwrap().rules.clone();
        assert_eq!(shown.len(), 1, "the tab still shows its copy");
        let mut toggled = shown.clone();
        toggled[0].enabled = false;
        assert!(!view.apply(Change::Rules(toggled), "Disabled."));
        let (ok, notice) = view.notice.clone().unwrap();
        assert!(!ok && notice.contains("changed outside KGet"), "{notice}");
        let on_disk = Config::load().unwrap().rules;
        assert_eq!(on_disk.len(), 2);
        assert!(on_disk[0].enabled, "nothing was written");
        // Reloaded: the next change keeps both rules.
        assert_eq!(view.count(), 2);
        let moved_list = moved(&view.config().unwrap().rules.clone(), 1, true);
        assert!(view.apply(Change::Rules(moved_list), "Moved."));
        let names: Vec<_> = Config::load()
            .unwrap()
            .rules
            .into_iter()
            .map(|r| r.name)
            .collect();
        assert_eq!(names, ["From CLI", "ISOs"]);

        // An invalid file is never overwritten.
        std::fs::write(&path, "{ not json").unwrap();
        view.invalidate();
        assert!(!view.apply(Change::Organizing(false), "Off."));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ not json");
        kget::config::set_config_dir_override(None);
    }

    #[test]
    fn adding_editing_and_moving_rules() {
        let rules = vec![rule("a"), rule("b")];
        let added = with_rule(&rules, None, rule("c")).unwrap();
        assert_eq!(
            added.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        // Names stay unique, ignoring case; a rule may keep its own name.
        assert!(with_rule(&rules, None, rule("A")).is_err());
        assert!(with_rule(&rules, Some(1), rule("A")).is_err());
        let mut renamed = rule("B");
        renamed.enabled = false;
        let edited = with_rule(&rules, Some(1), renamed).unwrap();
        assert_eq!(edited[1].name, "B");
        assert!(!edited[1].enabled);
        assert!(with_rule(&rules, None, rule("builtin:x")).is_err());

        let up = moved(&added, 2, true);
        assert_eq!(
            up.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            ["a", "c", "b"]
        );
        assert_eq!(moved(&added, 0, true), added);
        assert_eq!(moved(&added, 2, false), added);
    }
}
