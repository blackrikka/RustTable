#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! 화면. 시작 화면([`lobby`])과 테이블 화면([`table`])을 오간다.
mod assets;
mod board;
mod chat;
mod coc_sheet;
mod dice3d;
mod docs;
mod fog;
#[cfg(feature = "harness")]
mod harness;
mod ink;
mod library;
mod lobby;
mod menu;
mod mixer;
mod pages;
mod props;
mod session;
mod side;
mod sound;
mod table;
mod text;
mod theme;
mod token;
mod weather;

use eframe::egui;

struct App {
    lobby: lobby::Lobby,
    table: Option<table::Table>,
    #[cfg(feature = "harness")]
    harness: harness::Harness,
}

const SAVE_KEY: &str = "lobby";

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        match &mut self.table {
            Some(t) => {
                let next = t.update(ctx);
                self.lobby.prefs = t.prefs;
                if let table::Next::Leave(why) = next {
                    self.lobby.error = why;
                    // 여기서 호스트가 저장을 마치고 닫힌다.
                    self.table = None;
                    self.lobby.refresh();
                }
            }
            None => {
                if let Some(start) = self.lobby.update(ctx) {
                    match start.open(ctx) {
                        Ok(t) => {
                            self.lobby.error = None;
                            self.table = Some(t);
                        }
                        Err(e) => self.lobby.error = Some(e),
                    }
                    ctx.request_repaint();
                }
            }
        }
        #[cfg(feature = "harness")]
        self.harness.after_frame(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if !cfg!(feature = "harness") {
            eframe::set_value(storage, SAVE_KEY, &self.lobby);
        }
    }

    #[cfg(feature = "harness")]
    fn raw_input_hook(&mut self, _: &egui::Context, raw: &mut egui::RawInput) {
        self.harness.feed(raw);
    }
}

fn main() -> eframe::Result {
    let viewport = egui::ViewportBuilder::default()
        .with_title("RustTable")
        .with_inner_size([1360.0, 840.0])
        .with_min_inner_size([960.0, 600.0]);
    // 자동 검증은 작업을 방해하지 않도록 화면 밖에서 돈다.
    #[cfg(feature = "harness")]
    let viewport = viewport.with_position([-6000.0, -6000.0]).with_active(false).with_taskbar(false);

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // 창 위치와 패널 크기도 저장되므로, 검증이 사용자의 설정 파일을 건드리면 안 된다.
    #[cfg(feature = "harness")]
    {
        options.persist_window = false;
        options.persistence_path = Some(std::env::temp_dir().join(format!("rusttable-harness-{}", std::process::id())).join("app.ron"));
    }
    eframe::run_native(
        "RustTable",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            let saved = cc.storage.filter(|_| !cfg!(feature = "harness")).and_then(|s| eframe::get_value(s, SAVE_KEY));
            let mut app = App {
                lobby: saved.unwrap_or_default(),
                table: None,
                #[cfg(feature = "harness")]
                harness: harness::Harness::from_args(),
            };
            #[cfg(feature = "harness")]
            app.harness.prefill(&mut app.lobby);
            app.lobby.look_for_update(&cc.egui_ctx);
            Ok(Box::new(app))
        }),
    )
}
