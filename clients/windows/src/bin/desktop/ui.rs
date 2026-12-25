use std::cell::RefCell;
use std::sync::atomic::Ordering;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows::Win32::Media::Speech::{ISpVoice, SPF_ASYNC, SPF_IS_NOT_XML, SPF_PURGEBEFORESPEAK, SpVoice};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::worker::{self, Controls, Notice, Request};

const TALK: u16 = 1;
const ASK: u16 = 2;
const STOP: u16 = 3;
const WIDTH: i32 = 438;
const HEIGHT: i32 = 238;
const SPEECH: [Option<&str>; 3] = [
    None,
    Some("openai:gpt-4o-mini-transcribe"),
    Some("gemini:gemini-3.5-flash-lite"),
];
const EM_LIMITTEXT: u32 = 0x00c5;

thread_local! {
    static PANEL: RefCell<Option<Panel>> = const { RefCell::new(None) };
}

struct Panel {
    talk: HWND,
    ask: HWND,
    stop: HWND,
    input: HWND,
    provider: HWND,
    status: HWND,
    response: HWND,
    mark: HWND,
    mark_until: Option<Instant>,
    active: Option<Active>,
    speaker: Option<ISpVoice>,
}

struct Active {
    controls: Arc<Controls>,
    notices: mpsc::Receiver<Notice>,
    listening: bool,
    speak: bool,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().filter(|&unit| unit != 0).chain([0]).collect()
}

fn set_text(window: HWND, text: &str) {
    let text = wide(text);
    let _ = unsafe { SetWindowTextW(window, PCWSTR(text.as_ptr())) };
}

fn read_text(window: HWND) -> String {
    let mut text = [0; 2049];
    let filled = unsafe { GetWindowTextW(window, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..filled])
}

fn panel(f: impl FnOnce(&mut Panel)) {
    PANEL.with_borrow_mut(|slot| {
        if let Some(panel) = slot {
            f(panel);
        }
    });
}

impl Panel {
    fn start(&mut self, request: Request) {
        let speak = matches!(request, Request::Voice(_));
        let controls = Arc::new(Controls::default());
        let (notify, notices) = mpsc::channel();
        let thread_controls = Arc::clone(&controls);
        match std::thread::Builder::new()
            .name("bfall-desktop-session".into())
            .spawn(move || worker::work(request, thread_controls, notify))
        {
            Ok(_) => {
                self.active = Some(Active {
                    controls,
                    notices,
                    listening: false,
                    speak,
                });
                self.clear_voice();
                set_text(self.status, "Starting BFALL…");
                set_text(self.response, "");
                unsafe {
                    let _ = EnableWindow(self.talk, false);
                    let _ = EnableWindow(self.ask, false);
                    let _ = EnableWindow(self.stop, true);
                }
            }
            Err(error) => set_text(self.response, &format!("Could not start BFALL: {error}")),
        }
    }

    fn clear_voice(&mut self) {
        if let Some(speaker) = &self.speaker {
            let flags = (SPF_ASYNC.0 | SPF_PURGEBEFORESPEAK.0 | SPF_IS_NOT_XML.0) as u32;
            let _ = unsafe { speaker.Speak(w!(""), flags, None) };
        }
    }

    fn say(&mut self, text: &str) {
        let current = read_text(self.response);
        let combined = if current.is_empty() {
            text.to_owned()
        } else {
            format!("{current}\r\n{text}")
        };
        set_text(self.response, &combined);
        if self.active.as_ref().is_some_and(|task| task.speak)
            && let Some(speaker) = &self.speaker
        {
            let text = wide(text);
            let flags = (SPF_ASYNC.0 | SPF_IS_NOT_XML.0) as u32;
            let _ = unsafe { speaker.Speak(PCWSTR(text.as_ptr()), flags, None) };
        }
    }

    fn finish(&mut self, result: Result<(), String>) {
        let canceled = self
            .active
            .as_ref()
            .is_some_and(|task| task.controls.cancel.load(Ordering::Relaxed));
        self.active = None;
        set_text(self.talk, "Talk");
        set_text(self.status, if canceled { "Stopped" } else { "Ready · Guide mode" });
        if let Err(error) = result
            && !canceled
        {
            set_text(self.response, &error);
        }
        unsafe {
            let _ = EnableWindow(self.ask, true);
            let _ = EnableWindow(self.talk, true);
            let _ = EnableWindow(self.stop, false);
        }
    }

    fn command(&mut self, id: u16) {
        if id == STOP {
            if let Some(task) = &self.active {
                task.controls.cancel.store(true, Ordering::Relaxed);
                set_text(self.status, "Stopping…");
                unsafe {
                    let _ = EnableWindow(self.talk, false);
                };
            }
            self.clear_voice();
            unsafe {
                let _ = ShowWindow(self.mark, SW_HIDE);
            }
            return;
        }
        if let Some(active) = self.active.as_mut() {
            if id == TALK && active.listening {
                active.listening = false;
                active.controls.finish.store(true, Ordering::Relaxed);
                set_text(self.talk, "Talk");
                set_text(self.status, "Transcribing…");
                unsafe {
                    let _ = EnableWindow(self.talk, false);
                };
            }
            return;
        }
        match id {
            TALK => {
                let selected = unsafe { SendMessageW(self.provider, CB_GETCURSEL, None, None) }.0;
                let model = SPEECH.get(selected as usize).copied().flatten();
                self.start(Request::Voice(model));
            }
            ASK => {
                let text = read_text(self.input);
                if !text.trim().is_empty() {
                    self.start(Request::Text(text.trim().to_owned()));
                    set_text(self.input, "");
                }
            }
            _ => {}
        }
    }
}

fn tick(window: HWND) {
    loop {
        let notice = PANEL.with_borrow_mut(|slot| {
            let panel = slot.as_mut()?;
            if panel.mark_until.is_some_and(|t| Instant::now() >= t) {
                panel.mark_until = None;
                unsafe {
                    let _ = ShowWindow(panel.mark, SW_HIDE);
                }
            }
            match panel.active.as_mut()?.notices.try_recv() {
                Ok(notice) => Some(notice),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(Notice::Done(Err("BFALL worker closed.".into()))),
            }
        });
        match notice {
            None => break,
            Some(Notice::Consent(question, reply)) => {
                let question = wide(&question);
                let answer = unsafe {
                    MessageBoxW(
                        Some(window),
                        PCWSTR(question.as_ptr()),
                        w!("BFALL privacy"),
                        MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
                    )
                };
                let _ = reply.send(answer == IDYES);
            }
            Some(Notice::Status(status)) => panel(|p| set_text(p.status, &status)),
            Some(Notice::Listening) => panel(|p| {
                if let Some(active) = p.active.as_mut() {
                    active.listening = true;
                    set_text(p.talk, "Finish talking");
                    set_text(p.status, "Listening · microphone is on");
                    unsafe {
                        let _ = EnableWindow(p.talk, true);
                    };
                }
            }),
            Some(Notice::Say(text)) => panel(|p| p.say(&text)),
            Some(Notice::Point(x, y)) => panel(|p| {
                p.mark_until = Some(Instant::now() + Duration::from_secs(5));
                unsafe {
                    let _ = SetWindowPos(
                        p.mark,
                        Some(HWND_TOPMOST),
                        x + 10,
                        y + 6,
                        110,
                        26,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            }),
            Some(Notice::Done(result)) => panel(|p| p.finish(result)),
        }
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
            panel(|p| p.command(wparam.0 as u16));
            LRESULT(0)
        }
        WM_TIMER => {
            tick(hwnd);
            LRESULT(0)
        }
        WM_CLOSE => {
            panel(|p| p.command(STOP));
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

fn control(
    parent: HWND,
    class: PCWSTR,
    text: PCWSTR,
    style: u32,
    id: u16,
    rect: [i32; 4],
) -> windows::core::Result<HWND> {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            text,
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(style),
            rect[0],
            rect[1],
            rect[2],
            rect[3],
            Some(parent),
            Some(HMENU(id as isize as *mut _)),
            None,
            None,
        )
    }
}

pub fn run() -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let instance = GetModuleHandleW(None)?;
        let name = w!("BFALLDesktop");
        let icon = LoadIconW(Some(instance.into()), PCWSTR(std::ptr::without_provenance(1))).unwrap_or_default();
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: name,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            hIcon: icon,
            hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut _),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let mut work = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some((&mut work as *mut RECT).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )?;
        let window = CreateWindowExW(
            WS_EX_TOPMOST,
            name,
            w!("BFALL Companion"),
            WS_POPUP | WS_CAPTION | WS_SYSMENU,
            work.right - WIDTH - 24,
            work.bottom - HEIGHT - 24,
            WIDTH,
            HEIGHT,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        // Exclude the panel and its conversation from the captured display.
        SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE)?;
        let talk = control(window, w!("BUTTON"), w!("Talk"), WS_TABSTOP.0, TALK, [12, 10, 113, 30])?;
        let stop = control(window, w!("BUTTON"), w!("Stop"), WS_TABSTOP.0, STOP, [342, 10, 68, 30])?;
        let provider = control(
            window,
            w!("COMBOBOX"),
            w!(""),
            CBS_DROPDOWNLIST as u32 | WS_TABSTOP.0,
            103,
            [135, 11, 198, 145],
        )?;
        for item in [
            w!("Configured speech provider"),
            w!("OpenAI speech recognition"),
            w!("Gemini speech recognition"),
        ] {
            SendMessageW(provider, CB_ADDSTRING, None, Some(LPARAM(item.as_ptr() as isize)));
        }
        SendMessageW(provider, CB_SETCURSEL, Some(WPARAM(0)), None);
        let input = control(
            window,
            w!("EDIT"),
            w!(""),
            WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
            101,
            [12, 49, 320, 25],
        )?;
        SendMessageW(input, EM_LIMITTEXT, Some(WPARAM(2048)), None);
        let ask = control(window, w!("BUTTON"), w!("Ask"), WS_TABSTOP.0, ASK, [342, 47, 68, 28])?;
        let status = control(
            window,
            w!("STATIC"),
            w!("Ready · Guide mode"),
            0,
            100,
            [12, 83, 398, 20],
        )?;
        let response = control(
            window,
            w!("EDIT"),
            w!(""),
            WS_BORDER.0 | WS_VSCROLL.0 | WS_TABSTOP.0 | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
            102,
            [12, 106, 398, 87],
        )?;
        let mark = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            w!("STATIC"),
            w!("◀  BFALL"),
            WS_POPUP | WS_BORDER,
            0,
            0,
            110,
            26,
            Some(window),
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(mark, windows::Win32::Foundation::COLORREF(0), 235, LWA_ALPHA)?;
        SetWindowDisplayAffinity(mark, WDA_EXCLUDEFROMCAPTURE)?;
        let speaker = CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER).ok();
        PANEL.with_borrow_mut(|p| {
            *p = Some(Panel {
                talk,
                ask,
                stop,
                input,
                provider,
                status,
                response,
                mark,
                mark_until: None,
                active: None,
                speaker,
            });
        });
        let _ = EnableWindow(stop, false);
        let _ = ShowWindow(window, SW_SHOW);
        if SetTimer(Some(window), 1, 25, None) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        let mut msg = MSG::default();
        loop {
            match GetMessageW(&mut msg, None, 0, 0).0 {
                0 => break,
                -1 => return Err(windows::core::Error::from_thread()),
                _ if IsDialogMessageW(window, &msg).as_bool() => {}
                _ => {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
        }
        PANEL.with_borrow_mut(|p| {
            p.take();
        });
    }
    Ok(())
}

pub fn startup_error(error: &str) {
    let text = wide(error);
    unsafe { MessageBoxW(None, PCWSTR(text.as_ptr()), w!("BFALL"), MB_OK | MB_ICONERROR) };
}
