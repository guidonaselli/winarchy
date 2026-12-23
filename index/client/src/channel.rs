// Un extremo de la tubería, con un plazo que vale para todo el intercambio. Lo usan el cliente y el servicio.
use std::io::{Error, ErrorKind, Result};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects, WaitForSingleObject};

pub struct Event(OwnedHandle);

impl Event {
    pub fn new() -> Result<Self> {
        let h = unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) };
        if h.is_null() { Err(Error::last_os_error()) } else { Ok(Self(unsafe { OwnedHandle::from_raw_handle(h) })) }
    }

    pub fn set(&self) {
        unsafe { SetEvent(self.raw()) };
    }

    pub fn wait(&self, time: Duration) -> bool {
        unsafe { WaitForSingleObject(self.raw(), time.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    pub fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }
}

pub struct Channel<'a> {
    pipe: OwnedHandle,
    io: Event,
    stop: Option<&'a Event>,
    pub deadline: Option<Instant>,
}

impl<'a> Channel<'a> {
    pub fn new(pipe: OwnedHandle, stop: Option<&'a Event>) -> Result<Self> {
        Ok(Self { pipe, io: Event::new()?, stop, deadline: None })
    }

    pub fn raw(&self) -> HANDLE {
        self.pipe.as_raw_handle()
    }

    pub fn within(&mut self, time: Duration) {
        self.deadline = Some(Instant::now() + time);
    }

    // Un pedido pendiente nunca sobrevive a esta función: el núcleo escribiría sobre memoria ya liberada.
    pub fn wait(&self, start: impl FnOnce(*mut OVERLAPPED) -> i32) -> Result<usize> {
        let mut ov = OVERLAPPED { hEvent: self.io.raw(), ..Default::default() };
        let mut late = None;
        if start(&mut ov) == 0 {
            match unsafe { GetLastError() } {
                ERROR_IO_PENDING => {
                    let ms = self.deadline.map_or(INFINITE, |d| d.saturating_duration_since(Instant::now()).as_millis().min(60_000) as u32);
                    let events = [self.io.raw(), self.stop.map_or(std::ptr::null_mut(), Event::raw)];
                    late = match unsafe { WaitForMultipleObjects(1 + self.stop.is_some() as u32, events.as_ptr(), 0, ms) } {
                        WAIT_OBJECT_0 => None,
                        WAIT_TIMEOUT => Some(ErrorKind::TimedOut),
                        _ => Some(ErrorKind::Interrupted),
                    };
                    if late.is_some() {
                        unsafe { CancelIoEx(self.raw(), &ov) };
                    }
                }
                e => return Err(Error::from_raw_os_error(e as i32)),
            }
        }
        let mut moved = 0;
        let ok = unsafe { GetOverlappedResult(self.raw(), &ov, &mut moved, 1) } != 0;
        match late {
            Some(why) => Err(why.into()),
            None if ok => Ok(moved as usize),
            None => Err(Error::last_os_error()),
        }
    }

    pub fn read(&self, buf: &mut [u8]) -> Result<usize> {
        self.wait(|ov| unsafe { ReadFile(self.raw(), buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut(), ov) })
    }

    fn read_exact(&self, mut buf: &mut [u8]) -> Result<()> {
        while !buf.is_empty() {
            match self.read(buf)? {
                0 => return Err(ErrorKind::UnexpectedEof.into()),
                n => buf = &mut buf[n..],
            }
        }
        Ok(())
    }

    pub fn receive(&self, max: usize) -> Result<Vec<u8>> {
        let mut len = [0; 4];
        self.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        if len > max {
            return Err(ErrorKind::InvalidData.into());
        }
        let mut body = vec![0; len];
        self.read_exact(&mut body)?;
        Ok(body)
    }

    pub fn send(&self, body: &[u8]) -> Result<()> {
        let frame = [&(body.len() as u32).to_le_bytes(), body].concat();
        let mut left = &frame[..];
        while !left.is_empty() {
            let n = self.wait(|ov| unsafe { WriteFile(self.raw(), left.as_ptr(), left.len() as u32, std::ptr::null_mut(), ov) })?;
            left = &left[n..];
        }
        Ok(())
    }
}
