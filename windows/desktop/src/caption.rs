use tauri::WebviewWindow;

#[tauri::command]
pub fn caption(window: WebviewWindow, action: &str) -> Result<bool, String> {
    let run = || -> tauri::Result<bool> {
        match action {
            "state" => return window.is_maximized(),
            "minimize" => window.minimize()?,
            "maximize" if window.is_maximized()? => window.unmaximize()?,
            "maximize" => window.maximize()?,
            // close löst CloseRequested inklusive Rückfrage aus.
            "close" => window.close()?,
            "drag" => window.start_dragging()?,
            #[cfg(windows)]
            "menu" => native::menu(&window)?,
            _ => return Ok(false),
        }
        Ok(false)
    };
    run().map_err(|error| error.to_string())
}

#[cfg(windows)]
pub mod native {
    use tauri::WebviewWindow;
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::ScreenToClient,
        UI::{
            HiDpi::GetDpiForWindow,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    };

    pub fn install(window: &WebviewWindow) -> tauri::Result<()> {
        let view = window.clone();
        window.run_on_main_thread(move || unsafe {
            // Comctl32 verlangt den Thread des Fensters. Bei Fehlschlag
            // bleiben alle Schaltflächen über die WebView bedienbar.
            if let Ok(handle) = view.hwnd() {
                SetWindowSubclass(handle.0, Some(hit_test), 1, 0);
            }
        })
    }

    unsafe extern "system" fn hit_test(
        hwnd: HWND,
        message: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        if message == WM_NCDESTROY {
            RemoveWindowSubclass(hwnd, Some(hit_test), id);
        }
        // Im Nichtclientbereich gelangen Klicks nicht zur WebView.
        if w == HTMAXBUTTON as usize {
            match message {
                WM_NCLBUTTONDOWN => return 0,
                WM_NCLBUTTONUP => {
                    let command = if IsZoomed(hwnd) != 0 {
                        SC_RESTORE
                    } else {
                        SC_MAXIMIZE
                    };
                    PostMessageW(hwnd, WM_SYSCOMMAND, command as usize, 0);
                    return 0;
                }
                _ => {}
            }
        }
        let result = DefSubclassProc(hwnd, message, w, l);
        if message == WM_NCHITTEST && result == HTCLIENT as LRESULT {
            let mut cursor = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            let mut client = RECT::default();
            if ScreenToClient(hwnd, &mut cursor) != 0 && GetClientRect(hwnd, &mut client) != 0 {
                // Die rechte Gruppe in caption.css hat drei Knöpfe à 46 DIP.
                // Windows 11 erkennt hier das Ziel für die Andocklayouts.
                let dpi = GetDpiForWindow(hwnd).max(96) as i32;
                let right = (client.right - cursor.x) * 96;
                if right > 46 * dpi
                    && right <= 92 * dpi
                    && cursor.y >= 0
                    && cursor.y * 96 < 43 * dpi
                {
                    return HTMAXBUTTON as LRESULT;
                }
            }
        }
        result
    }

    pub fn menu(window: &WebviewWindow) -> tauri::Result<()> {
        let hwnd = window.hwnd()?.0;
        unsafe {
            let menu = GetSystemMenu(hwnd, 0);
            let mut cursor = POINT::default();
            if !menu.is_null() && GetCursorPos(&mut cursor) != 0 {
                let maximized = IsZoomed(hwnd) != 0;
                for (command, enabled) in [
                    (SC_RESTORE, maximized),
                    (SC_MOVE, !maximized),
                    (SC_SIZE, !maximized),
                    (SC_MAXIMIZE, !maximized),
                ] {
                    EnableMenuItem(
                        menu,
                        command,
                        MF_BYCOMMAND | if enabled { MF_ENABLED } else { MF_GRAYED },
                    );
                }
                let cmd = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    cursor.x,
                    cursor.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                if cmd != 0 {
                    PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
                }
            }
        }
        Ok(())
    }
}
