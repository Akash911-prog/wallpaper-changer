use core::set_wallpaper;
use std::{
    path::{Path, PathBuf},
    thread,
};

use gallery::init_ui;
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use log::{debug, info};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetMessageW, MSG, TranslateMessage,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // core initialises its own logger slice first, then hands off to gallery.
    if let Err(e) = shared::logger::init("core") {
        eprintln!("[core] logger init failed: {}", e);
    }
    info!("core: starting application");
    let hotkey = HotKey::new(Some(Modifiers::ALT), Code::KeyW);
    let hotkey_id = hotkey.id();

    // This thread creates the manager AND pumps messages.
    thread::spawn(move || {
        let manager = GlobalHotKeyManager::new().expect("manager");
        manager.register(hotkey).expect("register");

        let mut msg = MSG::default();
        unsafe {
            // blocks until Windows puts a message in this thread's queue
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg); // <- this is what fires your event
            }
        }
        // `manager` must stay alive until here, or the hotkey unregisters
    });

    // Main thread: same as before
    let receiver = GlobalHotKeyEvent::receiver();
    loop {
        let Ok(event) = receiver.recv() else { break };
        if event.id == hotkey_id && event.state == HotKeyState::Pressed {
            match init_ui() {
                Ok(path) => {
                    debug!("Chosen Path: {}", path);
                    let clean: PathBuf = Path::new(&path).components().collect();
                    info!("clean path: {}", clean.display());
                    let _ = set_wallpaper(clean.to_str().unwrap());
                }
                Err(e) => info!("No selection: {}", e),
            }
            // Drain any hotkey presses/repeats queued while the gallery was open.
            while receiver.try_recv().is_ok() {}
        }
    }
    Ok(())
    // info!("core: application exited");
}
