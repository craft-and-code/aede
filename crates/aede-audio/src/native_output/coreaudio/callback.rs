//! Owned HAL callback registrations. Unsafe access is confined to C ABI data
//! and the one render state guarded against reentry; no callback performs I/O.
use super::{
    api::{self, BufferList, Property},
    context::{Context, REGISTRY},
    device::{self, Prepared},
};
use crate::dop::Payload;
use crate::native_output::state::{Fault, Signals};
use crate::{
    dop::{Format, render::Renderer as DopRenderer},
    queue::PcmConsumer,
};
use std::{
    cell::UnsafeCell,
    ffi::c_void,
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) enum Renderer {
    Dop(DopRenderer),
    #[cfg(feature = "integer-output")]
    Pcm(crate::integer_output::render::Renderer),
}
impl Renderer {
    #[cfg(test)]
    fn new(
        input: PcmConsumer<Payload>,
        format: Format,
        carrier: crate::dop::Carrier,
        signals: Arc<Signals>,
    ) -> Self {
        Self::Dop(DopRenderer::new(input, format, carrier, signals))
    }
    fn frame_bytes(&self) -> usize {
        match self {
            Self::Dop(r) => r.frame_bytes(),
            #[cfg(feature = "integer-output")]
            Self::Pcm(r) => r.frame_bytes(),
        }
    }
    fn channels(&self) -> usize {
        match self {
            Self::Dop(r) => r.channels(),
            #[cfg(feature = "integer-output")]
            Self::Pcm(r) => r.channels(),
        }
    }
    fn render(&mut self, out: &mut [u8]) {
        match self {
            Self::Dop(r) => r.render(out),
            #[cfg(feature = "integer-output")]
            Self::Pcm(r) => r.render(out),
        }
    }
}
impl From<DopRenderer> for Renderer {
    fn from(r: DopRenderer) -> Self {
        Self::Dop(r)
    }
}
pub(super) struct Client {
    pub(super) signals: Arc<Signals>,
    busy: AtomicBool,
    renderer: UnsafeCell<Renderer>,
    frame_bytes: usize,
    channels: usize,
    maximum_bytes: usize,
}
impl Client {
    pub(super) fn new(
        renderer: impl Into<Renderer>,
        signals: Arc<Signals>,
        frame_limit: usize,
    ) -> Self {
        let renderer = renderer.into();
        let frame_bytes = renderer.frame_bytes();
        let channels = renderer.channels();
        Self {
            signals,
            busy: AtomicBool::new(false),
            renderer: UnsafeCell::new(renderer),
            frame_bytes,
            channels,
            maximum_bytes: frame_limit * frame_bytes,
        }
    }
}
struct Busy<'a>(&'a AtomicBool);
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

fn start_when_ready(
    mut current: impl FnMut() -> Result<(), String>,
    mut start: impl FnMut() -> i32,
    mut stop: impl FnMut() -> Result<(), String>,
) -> Result<(), String> {
    current()?;
    let mut status = start();
    // A failed HAL Start can leave a partially started I/O context. Stop it
    // before the one EAGAIN retry; repeating Start on that context alone
    // cannot establish readiness. Source admission still remains closed.
    if status == 35 {
        current()?;
        stop()?;
        current()?;
        status = start();
    }
    api::status(status, "start native IOProc")
}

unsafe extern "C" fn render(
    _device: u32,
    _now: *const c_void,
    _input: *const BufferList,
    _input_time: *const c_void,
    output: *mut BufferList,
    _output_time: *const c_void,
    opaque: *mut c_void,
) -> i32 {
    REGISTRY
        .visit(opaque, |client| {
            // SAFETY: HAL supplies output storage for this callback; Context
            // protects the client for the complete closure lifetime.
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                render_client(client, output)
            })) {
                Ok(status) => status,
                Err(_) => {
                    client.signals.fail(Fault::Worker);
                    // SAFETY: the same HAL-owned output buffer; a failed render
                    // cannot unwind through C or publish further source bits.
                    unsafe { clear_output(output) }
                }
            }
        })
        .unwrap_or_else(|| {
            // SAFETY: even a late callback only receives HAL-owned output storage.
            unsafe { clear_output(output) }
        })
}

unsafe fn clear_output(output: *mut BufferList) -> i32 {
    if output.is_null() {
        return -50;
    }
    // SAFETY: the HAL callback contract supplies one valid buffer list.
    let list = unsafe { &mut *output };
    if list.count != 1 {
        return -50;
    }
    let buffer = &mut list.first;
    if buffer.size == 0 {
        return 0;
    }
    if buffer.data.is_null() || buffer.size as usize > 16384 * 8 * 4 {
        return -50;
    }
    // SAFETY: bounded writable HAL storage; zero is silent in every admitted
    // integer format and prevents retired tokens from writing programme bits.
    unsafe { ptr::write_bytes(buffer.data.cast::<u8>(), 0, buffer.size as usize) };
    0
}

unsafe fn render_client(client: &Client, output: *mut BufferList) -> i32 {
    if client
        .busy
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        client.signals.fail(Fault::Reentrant);
        return -50;
    }
    let _busy = Busy(&client.busy);
    if output.is_null() {
        client.signals.fail(Fault::Buffer);
        return -50;
    }
    // SAFETY: HAL vends a valid output AudioBufferList for this callback. The
    // prepared route has exactly one interleaved stream; never walk a guessed
    // flexible-array extent when that observation changes.
    let list = unsafe { &mut *output };
    if list.count != 1 {
        client.signals.fail(Fault::Buffer);
        return -50;
    }
    let buffer = &mut list.first;
    let size = buffer.size as usize;
    if size == 0 {
        return 0;
    }
    if buffer.data.is_null()
        || size > client.maximum_bytes
        || buffer.channels as usize != client.channels
        || !size.is_multiple_of(client.frame_bytes)
    {
        client.signals.fail(Fault::Buffer);
        if !buffer.data.is_null() && size <= client.maximum_bytes {
            // SAFETY: this HAL buffer owns `size` writable bytes; bounded above.
            unsafe { ptr::write_bytes(buffer.data.cast::<u8>(), 0, size) };
        }
        return -50;
    }
    // SAFETY: HAL owns one exclusive writable buffer of exactly `size` bytes.
    // Its capacity and complete channel-frame alignment were checked above.
    let bytes = unsafe { std::slice::from_raw_parts_mut(buffer.data.cast::<u8>(), size) };
    if client.signals.cancel.load(Ordering::Acquire) {
        bytes.fill(0);
        return 0;
    }
    // SAFETY: the nonblocking busy guard grants this call unique render access.
    // No control-thread operation touches Renderer until all callbacks retire.
    unsafe { &mut *client.renderer.get() }.render(bytes);
    0
}

unsafe extern "C" fn changed(
    _object: u32,
    _count: u32,
    _addresses: *const Property,
    opaque: *mut c_void,
) -> i32 {
    REGISTRY.visit(opaque, |client| {
        if !client.signals.cancel.load(Ordering::Acquire) {
            client.signals.changed.store(true, Ordering::Release);
            client.signals.fail(Fault::Route);
        }
    });
    0
}

pub(crate) struct Session {
    prepared: Option<Prepared>,
    context: Option<Context<'static>>,
    signals: Arc<Signals>,
    io: *mut c_void,
    observed: usize,
    started: bool,
    closed: bool,
}
impl Session {
    pub fn open(
        uid: &str,
        format: Format,
        input: PcmConsumer<Payload>,
        signals: Arc<Signals>,
    ) -> Result<Self, String> {
        Self::open_with(
            uid,
            super::format::Target::Dop(format),
            signals.clone(),
            |plan| {
                #[cfg(feature = "integer-output")]
                let carrier = match plan.encoding {
                    super::format::Encoding::Dop(carrier) => carrier,
                    #[cfg(feature = "integer-output")]
                    super::format::Encoding::Pcm(_) => {
                        return Err("mismatched native transport plan".into());
                    }
                };
                #[cfg(not(feature = "integer-output"))]
                let super::format::Encoding::Dop(carrier) = plan.encoding;
                Ok(Renderer::Dop(DopRenderer::new(
                    input, format, carrier, signals,
                )))
            },
        )
    }
    #[cfg(feature = "integer-output")]
    pub(crate) fn open_pcm(
        uid: &str,
        format: crate::format::IntegerPcmFormat,
        input: PcmConsumer<i32>,
        signals: Arc<Signals>,
        reserve: usize,
    ) -> Result<Self, String> {
        Self::open_with(
            uid,
            super::format::Target::Pcm(format),
            signals.clone(),
            |plan| {
                let super::format::Encoding::Pcm(adapter) = plan.encoding else {
                    return Err("mismatched native transport plan".into());
                };
                Ok(Renderer::Pcm(
                    crate::integer_output::render::Renderer::new(input, adapter, signals, reserve)
                        .with_output_channels(plan.virtual_format.channels as usize)?,
                ))
            },
        )
    }
    fn open_with(
        uid: &str,
        target: super::format::Target,
        signals: Arc<Signals>,
        renderer: impl FnOnce(super::format::Plan) -> Result<Renderer, String>,
    ) -> Result<Self, String> {
        let Prepared {
            lease,
            plan,
            frame_limit,
            tail,
            watched,
        } = device::prepare(uid, target, &|| signals.current())?;
        let built = renderer(plan)
            .map(|renderer| Box::new(Client::new(renderer, signals.clone(), frame_limit)));
        let (lease, client) = lease.checked(built)?;
        let (lease, context) = lease.checked(Context::new(&REGISTRY, client))?;
        let prepared = Prepared {
            lease,
            plan,
            frame_limit,
            tail,
            watched,
        };
        let mut session = Self {
            prepared: Some(prepared),
            context: Some(context),
            signals,
            io: ptr::null_mut(),
            observed: 0,
            started: false,
            closed: false,
        };
        if let Err(error) = session.register() {
            return match session.close() {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!("{error}; {cleanup}")),
            };
        }
        Ok(session)
    }
    fn pointer(&self) -> Result<*mut c_void, String> {
        self.context
            .as_ref()
            .map(Context::token)
            .ok_or_else(|| "DoP callback state is closed".into())
    }
    fn register(&mut self) -> Result<(), String> {
        let pointer = self.pointer()?;
        let prepared = self.prepared.as_ref().ok_or("DoP device is closed")?;
        for &(id, address) in &prepared.watched {
            prepared.lease.verify()?;
            // SAFETY: static C callback, copied address and generation-checked token.
            // Each successful registration is counted for symmetric removal.
            api::status(
                unsafe {
                    api::AudioObjectAddPropertyListener(id, &address, Some(changed), pointer)
                },
                "register route listener",
            )?;
            self.observed += 1;
        }
        let id = prepared.lease.backend().device;
        // SAFETY: the IOProc has the declared HAL ABI and an opaque token; output
        // stores one opaque registration, owned until successful destruction.
        api::status(
            unsafe { api::AudioDeviceCreateIOProcID(id, Some(render), pointer, &mut self.io) },
            "create DoP IOProc",
        )?;
        if self.io.is_null() {
            return Err("CoreAudio returned a null DoP IOProc".into());
        }
        if prepared.lease.backend().input {
            let usage = api::StreamUsage {
                io: self.io as usize,
                streams: 1,
                enabled: 0,
            };
            api::set(id, Self::input_usage_property(), usage)?;
            Self::verify_input_disabled(id, self.io)?;
        }
        prepared.lease.verify()?;
        self.started = true;
        start_when_ready(
            || {
                self.signals.current()?;
                prepared.lease.verify()
            },
            // SAFETY: the retained IOProc belongs to this device. Failed starts
            // retain their registration; close still stops/destroys it once.
            || unsafe { api::AudioDeviceStart(id, self.io) },
            || {
                // SAFETY: the same retained IOProc, before any source admission.
                api::status(
                    unsafe { api::AudioDeviceStop(id, self.io) },
                    "retire failed IOProc start",
                )
            },
        )?;
        prepared.lease.verify()
    }
    pub fn verify(&self) -> Result<(), String> {
        let prepared = self.prepared.as_ref().ok_or("DoP device is closed")?;
        prepared.lease.verify()?;
        if prepared.lease.backend().input {
            Self::verify_input_disabled(prepared.lease.backend().device, self.io)?;
        }
        if api::get::<u32>(prepared.lease.backend().device, Property::global(b"fsiz"))? as usize
            != prepared.frame_limit
        {
            return Err("CoreAudio changed the DoP hardware buffer size".into());
        }
        Ok(())
    }
    fn input_usage_property() -> Property {
        Property {
            selector: u32::from_be_bytes(*b"suse"),
            scope: api::INPUT,
            element: 0,
        }
    }
    fn verify_input_disabled(device: u32, io: *mut c_void) -> Result<(), String> {
        let usage = api::get_initialized(
            device,
            Self::input_usage_property(),
            api::StreamUsage {
                io: io as usize,
                streams: 1,
                enabled: 0,
            },
        )?;
        if usage.io != io as usize || usage.streams != 1 || usage.enabled != 0 {
            return Err("CoreAudio did not disable capture for the output IOProc".into());
        }
        Ok(())
    }
    pub fn tail(&self) -> Duration {
        self.prepared.as_ref().map_or(Duration::ZERO, |p| p.tail)
    }
    pub fn close(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        self.closed = true;
        let Some(mut prepared) = self.prepared.take() else {
            return Ok(());
        };
        let id = prepared.lease.backend().device;
        let pointer = self.pointer()?;
        let mut errors = Vec::new();
        self.signals.cancel.store(true, Ordering::Release);
        if let Some(context) = self.context.as_ref() {
            context.detach();
        }
        // A poisoned preparation lock still has to allow retirement. The
        // callback token is already detached and no source bits can be sent.
        let _control = match device::control_guard() {
            Ok(guard) => Some(guard),
            Err(error) => {
                errors.push(error);
                None
            }
        };
        if self.started {
            // SAFETY: retained device/registration; stop precedes destruction.
            if let Err(error) = api::status(
                unsafe { api::AudioDeviceStop(id, self.io) },
                "stop DoP IOProc",
            ) {
                errors.push(error);
            }
        }
        let destroyed = if self.io.is_null() {
            true
        } else {
            // SAFETY: only this Session owns and destroys this registration.
            match api::status(
                unsafe { api::AudioDeviceDestroyIOProcID(id, self.io) },
                "destroy DoP IOProc",
            ) {
                Ok(()) => true,
                Err(error) => {
                    errors.push(error);
                    false
                }
            }
        };
        let mut detached = true;
        for &(object, address) in prepared.watched[..self.observed].iter().rev() {
            // SAFETY: the same callback/token/address as registration. Context
            // has detached new visitors; counted old visitors remain protected.
            if let Err(error) = api::status(
                unsafe {
                    api::AudioObjectRemovePropertyListener(object, &address, Some(changed), pointer)
                },
                "remove DoP route listener",
            ) {
                errors.push(error);
                detached = false;
            }
        }
        let idle = self.context.as_mut().is_none_or(Context::retire);
        if destroyed && idle {
            if let Err(error) = prepared.lease.restore() {
                errors.push(error);
            }
        } else {
            errors.push(
                "DoP IOProc retirement is unconfirmed; its lease is retained until process exit"
                    .into(),
            );
            std::mem::forget(prepared.lease);
        }
        if (!destroyed || !detached || !idle)
            && let Err(error) = device::retire(id)
        {
            errors.push(error);
        }
        self.io = ptr::null_mut();
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; "))
        }
    }
}

#[cfg(test)]
#[path = "callback_tests.rs"]
mod tests;
impl Drop for Session {
    fn drop(&mut self) {
        if let Err(error) = self.close() {
            eprintln!("DoP HAL cleanup failed: {error}");
        }
    }
}
