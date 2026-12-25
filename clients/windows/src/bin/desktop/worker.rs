use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use freefall_client_core::disclosure;
use freefall_client_core::owner;
use freefall_client_core::protocol::{BrainEvent, Mode};
use freefall_client_core::transport::WsTransport;
use freefall_client_core::{Client, ClientConfig};
use freefall_windows::{CLIENT_NAME, brain, win};

use crate::mic::Microphone;

pub enum Request {
    Text(String),
    Voice(Option<&'static str>),
}

#[derive(Default)]
pub struct Controls {
    pub finish: AtomicBool,
    pub cancel: AtomicBool,
}

pub enum Notice {
    Status(String),
    Consent(String, mpsc::Sender<bool>),
    Listening,
    Say(String),
    Point(i32, i32),
    Done(Result<(), String>),
}

const POLL: Duration = Duration::from_millis(30);
const RECORDING_LIMIT: Duration = Duration::from_secs(60);
const RESPONSE_LIMIT: Duration = Duration::from_secs(120);
const FRAME_INTERVAL: Duration = Duration::from_secs(1);

pub fn work(request: Request, controls: Arc<Controls>, notify: mpsc::Sender<Notice>) {
    let result = session(request, &controls, &notify);
    let _ = notify.send(Notice::Done(result));
}

fn session(request: Request, controls: &Controls, notify: &mpsc::Sender<Notice>) -> Result<(), String> {
    let voice = matches!(request, Request::Voice(_));
    let speak_model = match &request {
        Request::Voice(name) => *name,
        Request::Text(_) => None,
    };
    win::init()?;
    if controls.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let python = brain::bundled_python(&exe).ok_or("Install BFALL with its bundled runtime first.")?;
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    let token = owner::random_hex()?;
    let mut command = brain::command(&python, address, &token);
    if let Some(model) = speak_model {
        command.env("FREEFALL_STT", model);
    }
    drop(listener);
    let _brain = brain::StartedBrain::start(command, address, brain::START_WAIT)?;
    if controls.cancel.load(Ordering::Relaxed) {
        return Ok(());
    }

    let mut config = ClientConfig::new(CLIENT_NAME);
    config.mode = Mode::Guide;
    config.owner_token = Some(token);
    let backends = win::backends(None, false)?;
    let transport = WsTransport::connect(&format!("ws://{address}/v1/session"), Duration::from_secs(5))?;
    let mut client = Client::new(config, transport, backends);
    let monitor = win::monitor::Monitor::start()?;
    client.set_user_monitor(Box::new(move || monitor.drain()));
    let created = client.start(Duration::from_secs(5))?;
    if let Some(key) = created.missing_key_env {
        let sanitized = key
            .bytes()
            .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == b'_');
        let var = if sanitized { key.as_str() } else { "your model API key" };
        return Err(format!(
            "Configure {var} in your Windows user environment and restart BFALL."
        ));
    }
    if voice && matches!(created.stt.as_deref(), None | Some("off" | "none")) {
        return Err("Choose a speech provider before talking, or configure FREEFALL_STT.".into());
    }

    let share = if voice {
        "the primary display and your microphone"
    } else {
        "the primary display and your typed request"
    };
    let recipients = disclosure::line(&created, &disclosure::env_base_url);
    let (reply, consent) = mpsc::channel();
    let question = format!(
        "Share {share} for this request?\n\n{recipients}\n\nBFALL is in Guide mode. Press Esc twice or click Stop to end the request."
    );
    notify
        .send(Notice::Consent(question, reply))
        .map_err(|_| "BFALL closed")?;
    loop {
        if controls.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        match consent.try_recv() {
            Ok(true) => break,
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
            Err(mpsc::TryRecvError::Empty) => client.keep_alive(POLL),
        }
    }

    if !client.capture_once()? {
        return Err("Windows did not return a screen frame. Check screen capture access and retry.".into());
    }
    match request {
        Request::Text(text) => client.send_text(&text)?,
        Request::Voice(_) => {
            record(&mut client, controls, notify)?;
            if stopped(&mut client, controls)? {
                return Ok(());
            }
            client.end_audio()?;
        }
    }
    let _ = notify.send(Notice::Status("Working…".into()));
    answer(&mut client, controls, notify)
}

fn stopped(client: &mut Client<WsTransport>, controls: &Controls) -> Result<bool, String> {
    client.poll_user()?;
    Ok(client.stopped() || controls.cancel.load(Ordering::Relaxed))
}

fn record(client: &mut Client<WsTransport>, controls: &Controls, notify: &mpsc::Sender<Notice>) -> Result<(), String> {
    if stopped(client, controls)? {
        return Ok(());
    }
    let mut microphone = Microphone::start()?;
    let _ = notify.send(Notice::Listening);
    let started = Instant::now();
    let mut last_frame = started;
    let mut seq = 0;
    while !controls.finish.load(Ordering::Relaxed) && started.elapsed() < RECORDING_LIMIT {
        if stopped(client, controls)? {
            return Ok(());
        }
        microphone.drain(|pcm| {
            seq += 1;
            client.send_audio(seq, pcm)
        })?;
        if last_frame.elapsed() >= FRAME_INTERVAL {
            client.capture_once()?;
            last_frame = Instant::now();
        }
        if let Some(BrainEvent::Error(error)) = client.pump(POLL)? {
            return Err(error.message);
        }
    }
    microphone.stop()?;
    if !stopped(client, controls)? {
        microphone.drain(|pcm| {
            seq += 1;
            client.send_audio(seq, pcm)
        })?;
        if seq == 0 {
            return Err("No microphone audio was recorded. Try talking again.".into());
        }
    }
    Ok(())
}

fn answer(client: &mut Client<WsTransport>, controls: &Controls, notify: &mpsc::Sender<Notice>) -> Result<(), String> {
    let started = Instant::now();
    let mut last_frame = started;
    while started.elapsed() < RESPONSE_LIMIT {
        if stopped(client, controls)? {
            return Ok(());
        }
        match client.pump(POLL)? {
            Some(BrainEvent::Say(say)) => {
                let _ = notify.send(Notice::Say(say.text));
            }
            Some(BrainEvent::Label(label)) if label.label == "Paused" => return Ok(()),
            Some(BrainEvent::Label(label)) if !matches!(label.label.as_str(), "Paused" | "Listening") => {
                let _ = notify.send(Notice::Status(label.label));
            }
            Some(BrainEvent::Commands(batch)) => {
                for cmd in batch.cmds {
                    if let Some((x, y)) = client.guide_point(&cmd) {
                        let _ = notify.send(Notice::Point(x.round() as i32, y.round() as i32));
                    }
                }
            }
            Some(BrainEvent::TaskUpdated(task)) if task.state == "done" => return Ok(()),
            Some(BrainEvent::TaskUpdated(task)) if task.state == "stopped" => {
                return Err("BFALL stopped the request.".into());
            }
            Some(BrainEvent::Error(error)) if error.code == "audio" && error.message.contains("speech key") => {
                return Err(format!(
                    "{} Configure the key for the selected speech provider in your Windows user environment, then restart BFALL.",
                    error.message.replace(" See Settings.", "")
                ));
            }
            Some(BrainEvent::Error(error)) => return Err(error.message),
            _ => {}
        }
        if last_frame.elapsed() >= FRAME_INTERVAL {
            client.capture_once()?;
            last_frame = Instant::now();
        }
    }
    Err("The request timed out.".into())
}
