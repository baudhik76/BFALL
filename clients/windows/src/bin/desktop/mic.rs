use std::cell::UnsafeCell;
use std::mem::size_of;
use std::sync::mpsc::{self, Receiver, Sender};

use windows::Win32::Media::Audio::*;
use windows::Win32::Media::{MM_WIM_DATA, MMSYSERR_NOERROR};
use windows::core::PSTR;

const RATE: u32 = 24_000;
const CHUNK_BYTES: usize = (RATE / 20 * 2) as usize;
const HEADER_BYTES: u32 = size_of::<WAVEHDR>() as u32;

struct Buffer {
    header: Box<UnsafeCell<WAVEHDR>>,
    samples: Box<UnsafeCell<[u8; CHUNK_BYTES]>>,
    prepared: bool,
}

pub struct Microphone {
    input: HWAVEIN,
    buffers: Vec<Buffer>,
    ready: Receiver<usize>,
    callback: Box<Sender<usize>>,
    running: bool,
}

unsafe extern "system" fn on_buffer(_: HWAVEIN, message: u32, instance: usize, header: usize, _: usize) {
    if message == MM_WIM_DATA {
        // The driver has returned ownership of the header and samples. The receiver
        // reads them only after this notification. The sender outlives waveInClose.
        let sender = unsafe { &*(instance as *const Sender<usize>) };
        let _ = sender.send(header);
    }
}

fn check(code: u32, what: &str) -> Result<(), String> {
    if code == MMSYSERR_NOERROR {
        return Ok(());
    }
    let mut message = [0u16; 256];
    unsafe { waveInGetErrorTextW(code, &mut message) };
    let detail = String::from_utf16_lossy(&message[..message.iter().position(|&ch| ch == 0).unwrap_or(256)]);
    Err(format!("{what}: {detail} (Windows audio error {code})"))
}

impl Microphone {
    pub fn start() -> Result<Self, String> {
        let (notify, ready) = mpsc::channel();
        let callback = Box::new(notify);
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut input = HWAVEIN::default();
        check(
            // Buffers and callback live until the handle is reset and closed.
            unsafe {
                waveInOpen(
                    Some(&mut input),
                    WAVE_MAPPER,
                    &format,
                    Some(on_buffer as *const () as usize),
                    Some(&*callback as *const Sender<usize> as usize),
                    CALLBACK_FUNCTION,
                )
            },
            "Could not open the microphone. Check Windows microphone access",
        )?;
        let mut mic = Self {
            input,
            buffers: Vec::with_capacity(4),
            ready,
            callback,
            running: false,
        };
        for _ in 0..4 {
            let samples = Box::new(UnsafeCell::new([0; CHUNK_BYTES]));
            let header = Box::new(UnsafeCell::new(WAVEHDR {
                lpData: PSTR(samples.get().cast()),
                dwBufferLength: CHUNK_BYTES as u32,
                ..Default::default()
            }));
            mic.buffers.push(Buffer {
                header,
                samples,
                prepared: false,
            });
            let buffer = mic.buffers.last_mut().expect("new buffer");
            unsafe {
                check(
                    waveInPrepareHeader(input, buffer.header.get(), HEADER_BYTES),
                    "Prepare microphone buffer",
                )?;
                buffer.prepared = true;
                check(
                    waveInAddBuffer(input, buffer.header.get(), HEADER_BYTES),
                    "Queue microphone buffer",
                )?;
            }
        }
        check(unsafe { waveInStart(input) }, "Start recording")?;
        mic.running = true;
        Ok(mic)
    }

    pub fn drain(&mut self, mut send: impl FnMut(&[u8]) -> Result<(), String>) -> Result<(), String> {
        for _ in 0..self.buffers.len() {
            let Ok(address) = self.ready.try_recv() else { break };
            let buffer = self
                .buffers
                .iter()
                .find(|buffer| buffer.header.get() as usize == address)
                .ok_or("Windows returned an unknown microphone buffer")?;
            // The driver has returned this buffer and cannot write it again
            // until it is requeued.
            let bytes = unsafe { (*buffer.header.get()).dwBytesRecorded as usize };
            let pcm = unsafe { &*buffer.samples.get() }
                .get(..bytes)
                .ok_or("Windows returned an invalid microphone buffer size")?;
            if !pcm.is_empty() {
                send(pcm)?;
            }
            if self.running {
                check(
                    unsafe { waveInAddBuffer(self.input, buffer.header.get(), HEADER_BYTES) },
                    "Continue recording",
                )?;
            }
        }
        Ok(())
    }

    pub fn stop(&mut self) -> Result<(), String> {
        self.running = false;
        check(unsafe { waveInReset(self.input) }, "Stop recording")
    }
}

impl Drop for Microphone {
    fn drop(&mut self) {
        let _ = self.stop();
        for buffer in &mut self.buffers {
            if buffer.prepared {
                unsafe { waveInUnprepareHeader(self.input, buffer.header.get(), HEADER_BYTES) };
            }
        }
        // On a broken driver that refuses to close, the allocations must remain
        // valid for any callbacks or outstanding buffers.
        if unsafe { waveInClose(self.input) } != MMSYSERR_NOERROR {
            std::mem::forget(std::mem::take(&mut self.buffers));
            std::mem::forget(std::mem::replace(&mut self.callback, Box::new(mpsc::channel().0)));
        }
    }
}
