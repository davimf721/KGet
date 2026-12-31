//! Fonts of the system for the scripts that egui's own fonts do not have:
//! without them, a file name in Chinese or Arabic is a row of squares.
//!
//! These fonts take tens of megabytes, so each one is only read once a
//! character of its script is on the screen, on a thread.

use std::path::PathBuf;
use std::sync::mpsc;

use ab_glyph::Font as _;
use eframe::egui;

struct Script {
    /// Language code, as fontconfig has it
    lang: &'static str,
    has: fn(char) -> bool,
    /// Drawn by a font that can be used
    sample: char,
    /// In the fonts folder of Windows
    windows: &'static [&'static str],
    /// In /System/Library/Fonts
    mac: &'static [&'static str],
}

/// It has every script here.
const MAC_LAST: &str = "Supplemental/Arial Unicode.ttf";

const SCRIPTS: [Script; 7] = [
    Script {
        lang: "ja",
        has: |c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}'),
        sample: 'の',
        windows: &["YuGothM.ttc", "YuGothR.ttc", "meiryo.ttc", "msgothic.ttc"],
        mac: &["ヒラギノ角ゴシック W3.ttc"],
    },
    Script {
        lang: "ko",
        has: |c| matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7af}'),
        sample: '한',
        windows: &["malgun.ttf", "gulim.ttc"],
        mac: &["AppleSDGothicNeo.ttc"],
    },
    Script {
        lang: "zh-cn",
        // With the punctuation and the wide letters that go with it.
        has: |c| {
            matches!(c, '\u{2e80}'..='\u{303f}' | '\u{3100}'..='\u{312f}' | '\u{3400}'..='\u{9fff}'
            | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff65}' | '\u{20000}'..='\u{323af}')
        },
        sample: '下',
        windows: &["msyh.ttc", "msjh.ttc", "simsun.ttc"],
        mac: &["Hiragino Sans GB.ttc", "STHeiti Light.ttc"],
    },
    Script {
        lang: "ar",
        has: |c| matches!(c, '\u{0600}'..='\u{077f}' | '\u{08a0}'..='\u{08ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}'),
        sample: 'م',
        windows: &["segoeui.ttf", "tahoma.ttf"],
        mac: &["SFArabic.ttf", "GeezaPro.ttc"],
    },
    Script {
        lang: "he",
        has: |c| matches!(c, '\u{0590}'..='\u{05ff}' | '\u{fb1d}'..='\u{fb4f}'),
        sample: 'ש',
        windows: &["segoeui.ttf", "tahoma.ttf"],
        mac: &["SFHebrew.ttf"],
    },
    Script {
        lang: "th",
        has: |c| matches!(c, '\u{0e00}'..='\u{0e7f}'),
        sample: 'ก',
        windows: &["LeelawUI.ttf", "tahoma.ttf"],
        mac: &["ThonburiUI.ttc", "Supplemental/Thonburi.ttc"],
    },
    Script {
        lang: "hi",
        has: |c| matches!(c, '\u{0900}'..='\u{097f}'),
        sample: 'क',
        windows: &["Nirmala.ttc", "Nirmala.ttf"],
        mac: &["Kohinoor.ttc"],
    },
];

/// Where a script's font may be, best first, with the face in the file.
fn candidates(script: &Script) -> Vec<(PathBuf, u32)> {
    let in_folder = |folder: PathBuf, names: &[&str]| -> Vec<(PathBuf, u32)> {
        names.iter().map(|n| (folder.join(n), 0)).collect()
    };
    if cfg!(windows) {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
        in_folder(PathBuf::from(windows).join("Fonts"), script.windows)
    } else if cfg!(target_os = "macos") {
        let names = [script.mac, &[MAC_LAST]].concat();
        in_folder("/System/Library/Fonts".into(), &names)
    } else {
        // fontconfig comes with every Linux desktop.
        let list = std::process::Command::new("fc-match")
            .args(["-s", "-f", "%{file}\t%{index}\n"])
            .arg(format!(":lang={}", script.lang))
            .output();
        list.map(|o| parse_fc_match(&String::from_utf8_lossy(&o.stdout)))
            .unwrap_or_default()
    }
}

fn parse_fc_match(text: &str) -> Vec<(PathBuf, u32)> {
    text.lines()
        .filter_map(|line| line.split_once('\t'))
        // The high half names a style of a variable font.
        .map(|(file, index)| (file.into(), index.parse::<u32>().unwrap_or(0) & 0xffff))
        .take(40)
        .collect()
}

/// egui panics on a font it cannot use, so it is tried here first.
fn usable(bytes: &[u8], index: u32, sample: char) -> bool {
    ab_glyph::FontRef::try_from_slice_and_index(bytes, index).is_ok_and(|font| {
        let glyph = font.glyph_id(sample);
        glyph.0 != 0 && font.units_per_em().is_some() && font.outline(glyph).is_some()
    })
}

fn load(script: &Script) -> Option<egui::FontData> {
    candidates(script).into_iter().find_map(|(path, index)| {
        let bytes = std::fs::read(path).ok()?;
        usable(&bytes, index, script.sample).then(|| egui::FontData {
            index,
            ..egui::FontData::from_owned(bytes)
        })
    })
}

#[derive(Default)]
pub(super) struct SystemFonts {
    asked: [bool; SCRIPTS.len()],
    loading: Vec<mpsc::Receiver<(&'static str, egui::FontData)>>,
}

impl SystemFonts {
    /// At the end of a frame: looks at the text in it. A new font shows
    /// from the next frames on.
    pub fn update(&mut self, ctx: &egui::Context) {
        self.loading.retain(|rx| match rx.try_recv() {
            Ok((lang, data)) => {
                // After every font there is: the other letters do not change.
                let families =
                    [egui::FontFamily::Proportional, egui::FontFamily::Monospace].map(|family| {
                        egui::epaint::text::InsertFontFamily {
                            family,
                            priority: egui::epaint::text::FontPriority::Lowest,
                        }
                    });
                ctx.add_font(egui::epaint::text::FontInsert::new(
                    lang,
                    data,
                    families.into(),
                ));
                ctx.request_repaint();
                false
            }
            Err(e) => e == mpsc::TryRecvError::Empty,
        });
        if self.asked.iter().all(|asked| *asked) {
            return;
        }
        let mut layers: Vec<_> = ctx.memory(|m| m.layer_ids().collect());
        layers.push(egui::LayerId::background());
        let asked = &mut self.asked;
        let mut wanted = Vec::new();
        ctx.graphics(|graphics| {
            for list in layers.iter().filter_map(|layer| graphics.get(*layer)) {
                for shape in list.all_entries() {
                    each_text(&shape.shape, &mut |text| {
                        // Every script here is after Cyrillic and Greek.
                        for c in text.chars().filter(|c| *c >= '\u{0590}') {
                            if let Some(i) = SCRIPTS.iter().position(|s| (s.has)(c))
                                && !std::mem::replace(&mut asked[i], true)
                            {
                                wanted.push(&SCRIPTS[i]);
                            }
                        }
                    });
                }
            }
        });
        for script in wanted {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                if let Some(data) = load(script) {
                    let _ = tx.send((script.lang, data));
                    ctx.request_repaint();
                }
            });
            self.loading.push(rx);
        }
    }
}

fn each_text(shape: &egui::Shape, see: &mut impl FnMut(&str)) {
    match shape {
        egui::Shape::Text(t) => see(t.galley.text()),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| each_text(s, see)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draws(ctx: &egui::Context, text: &str) -> bool {
        let font = egui::FontId::proportional(13.0);
        ctx.fonts_mut(|f| f.has_glyphs(&font, text))
    }

    /// Icons and signs in the code of the app: egui draws a square for one
    /// that its fonts do not have, and nothing else says so.
    #[test]
    fn every_sign_in_the_code_can_be_drawn() {
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |_| {});
        let mut missing = Vec::new();
        let screens = [
            ("gui.rs", include_str!("gui.rs")),
            ("gui_browsers.rs", include_str!("gui_browsers.rs")),
            ("gui_history.rs", include_str!("gui_history.rs")),
            ("gui_login.rs", include_str!("gui_login.rs")),
            ("gui_pattern.rs", include_str!("gui_pattern.rs")),
            ("gui_privacy.rs", include_str!("gui_privacy.rs")),
            ("gui_rules.rs", include_str!("gui_rules.rs")),
            ("gui_saved.rs", include_str!("gui_saved.rs")),
            ("gui_settings.rs", include_str!("gui_settings.rs")),
            ("gui_torrent.rs", include_str!("gui_torrent.rs")),
            ("gui_tray.rs", include_str!("gui_tray.rs")),
            ("gui_update.rs", include_str!("gui_update.rs")),
            ("gui_when_done.rs", include_str!("gui_when_done.rs")),
            ("gui_zip.rs", include_str!("gui_zip.rs")),
        ];
        // A new screen has to come into the list. This file draws no text.
        let mut listed: Vec<_> = screens.iter().map(|(file, _)| file.to_string()).collect();
        listed.push("gui_fonts.rs".into());
        listed.sort();
        let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut there: Vec<_> = std::fs::read_dir(src)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|f| f.starts_with("gui") && f.ends_with(".rs"))
            .collect();
        there.sort();
        assert_eq!(listed, there, "the list of screens in this test");
        for (file, code) in screens {
            // Git may check the files out with CRLF on Windows.
            let code = code.replace("\r\n", "\n");
            let code = code.split("#[cfg(test)]\nmod tests").next().unwrap();
            // The arrow that `action_text` takes away is never drawn.
            let code = code.replace("strip_prefix(\"→ \")", "");
            for c in code.chars().filter(|c| !c.is_ascii()) {
                if !draws(&ctx, &c.to_string()) {
                    missing.push((file, c));
                }
            }
        }
        // In the errors of the library, which the window shows as they are.
        for c in ['–', '—', '…'] {
            if !draws(&ctx, &c.to_string()) {
                missing.push(("library", c));
            }
        }
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn a_name_in_another_script_brings_its_font() {
        let names = ["年度报告.pdf", "のりもの.zip", "한국어.iso", "تقرير.pdf"];
        let ctx = egui::Context::default();
        let mut fonts = SystemFonts::default();
        let frame = |fonts: &mut SystemFonts, names: &[&str]| {
            let _ = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.label("отчёт é.txt");
                    names.iter().for_each(|name| {
                        ui.label(*name);
                    });
                });
                fonts.update(ctx);
            });
        };
        frame(&mut fonts, &[]);
        assert_eq!(fonts.asked, [false; SCRIPTS.len()], "nothing to read yet");
        frame(&mut fonts, &names);
        assert_eq!(fonts.asked, [true, true, true, true, false, false, false]);

        // What this system has: a CI machine may come with no such fonts.
        let there: Vec<bool> = SCRIPTS[..4].iter().map(|s| load(s).is_some()).collect();
        assert!(
            !cfg!(target_os = "macos") || there == [true; 4],
            "{there:?}"
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !fonts.loading.is_empty() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
            frame(&mut fonts, &names);
        }
        frame(&mut fonts, &names);
        for (i, name) in [(2, names[0]), (0, names[1]), (1, names[2]), (3, names[3])] {
            assert!(!there[i] || draws(&ctx, name), "{name}");
        }
    }

    #[test]
    fn a_file_that_is_no_font_for_the_script_is_left_out() {
        assert!(!usable(b"not a font", 0, '下'));
        let ubuntu = egui::FontDefinitions::default().font_data["Ubuntu-Light"].clone();
        assert!(usable(&ubuntu.font, 0, 'a') && !usable(&ubuntu.font, 0, '下'));
        assert!(!usable(&ubuntu.font, 7, 'a'), "a face it does not have");
        let list = "/usr/share/fonts/NotoSansCJK.ttc\t2\n/f/V.ttf\t65537\nbroken\n";
        let expected = [("/usr/share/fonts/NotoSansCJK.ttc", 2), ("/f/V.ttf", 1)];
        assert_eq!(
            parse_fc_match(list),
            expected.map(|(f, i)| (PathBuf::from(f), i))
        );
    }
}
