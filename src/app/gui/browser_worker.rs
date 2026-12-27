//! 内置浏览器页面预览后台 CDP 工作线程。

use super::StatusNotice;
use std::time::Duration;


pub(super) enum BrowserCommand {
    Start(Option<String>),
    Stop,
    Capture,
    Navigate(String),
    Reload,
    Click(f64, f64),
    Scroll(f64, f64, f64),
    InsertText(String),
    PressKey(String),
}

pub(super) enum BrowserEvent {
    Frame(egui::ColorImage, u32, u32),
    CaptureDone,
    Notice(StatusNotice),
}

pub(super) fn spawn_browser_worker() -> (
    std::sync::mpsc::Sender<BrowserCommand>,
    std::sync::mpsc::Receiver<BrowserEvent>,
) {
    let (cmd_tx, cmd_rx) = std::sync::mpsc::channel::<BrowserCommand>();
    let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BrowserEvent>();
    let _ = std::thread::Builder::new()
        .name("sanctuary-browser-cdp".to_string())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            let capture_and_send =
                |rt: &tokio::runtime::Runtime, evt_tx: &std::sync::mpsc::Sender<BrowserEvent>| {
                    match rt.block_on(crate::sync::qzone_sync::chromium_capture_jpeg()) {
                        Ok(jpeg) => {
                            if let Ok(dyn_img) = image::load_from_memory(&jpeg) {
                                let rgba = dyn_img.to_rgba8();
                                let (w, h) = rgba.dimensions();
                                let color_img = egui::ColorImage::from_rgba_unmultiplied(
                                    [w as usize, h as usize],
                                    rgba.as_raw(),
                                );
                                let _ = evt_tx.send(BrowserEvent::Frame(color_img, w, h));
                                return;
                            }
                            let _ = evt_tx.send(BrowserEvent::CaptureDone);
                        }
                        Err(_) => {
                            let _ = evt_tx.send(BrowserEvent::CaptureDone);
                        }
                    }
                };

            while let Ok(cmd) = cmd_rx.recv() {
                match cmd {
                    BrowserCommand::Start(url) => {
                        let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                            "正在启动后台 Chromium...".to_string(),
                        )));
                        match rt.block_on(crate::sync::qzone_sync::start_manual_chromium(url)) {
                            Ok(port) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                                    format!("后台 Chromium 已启动 (CDP :{})", port),
                                )));
                                std::thread::sleep(Duration::from_millis(600));
                                capture_and_send(&rt, &evt_tx);
                            }
                            Err(e) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Err(
                                    format!("启动失败: {}", e),
                                )));
                            }
                        }
                    }
                    BrowserCommand::Stop => {
                        crate::sync::qzone_sync::stop_manual_chromium();
                        let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Ok(
                            "已关闭手动启动的后台 Chromium".to_string(),
                        )));
                    }
                    BrowserCommand::Capture => {
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Navigate(u) => {
                        match rt.block_on(crate::sync::qzone_sync::chromium_navigate(&u)) {
                            Ok(()) => {
                                std::thread::sleep(Duration::from_millis(450));
                                capture_and_send(&rt, &evt_tx);
                            }
                            Err(e) => {
                                let _ = evt_tx.send(BrowserEvent::Notice(StatusNotice::Err(
                                    format!("跳转失败: {}", e),
                                )));
                            }
                        }
                    }
                    BrowserCommand::Reload => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_reload());
                        std::thread::sleep(Duration::from_millis(450));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Click(x, y) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_click(x, y));
                        std::thread::sleep(Duration::from_millis(220));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::Scroll(x, y, dy) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_scroll(x, y, dy));
                        std::thread::sleep(Duration::from_millis(160));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::InsertText(txt) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_insert_text(&txt));
                        std::thread::sleep(Duration::from_millis(180));
                        capture_and_send(&rt, &evt_tx);
                    }
                    BrowserCommand::PressKey(key) => {
                        let _ = rt.block_on(crate::sync::qzone_sync::chromium_press_key(&key));
                        std::thread::sleep(Duration::from_millis(200));
                        capture_and_send(&rt, &evt_tx);
                    }
                }
            }
        });
    (cmd_tx, evt_rx)
}
