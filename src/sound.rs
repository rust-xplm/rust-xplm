// Licensed under either of:
/*
 * Apache License, Version 2.0:
 *
 * Copyright 2026 Sašo Kiselkov
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
/*
 * MIT license:
 *
 * Copyright (c) 2026 Sašo Kiselkov
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the "Software"),
 * to deal in the Software without restriction, including without limitation
 * the rights to use, copy, modify, merge, publish, distribute, sublicense,
 * and/or sell copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL
 * THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR
 * OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE,
 * ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR
 * OTHER DEALINGS IN THE SOFTWARE.
 */

//! In-memory PCM sound playback through X-Plane's audio system (wraps
//! `XPLMSound.h`).
//!
//! This covers the SDK's "basic wrapper" path: play an in-memory PCM16 buffer
//! on one of X-Plane's [`AudioBus`](crate::sound::AudioBus)es, position it in
//! 3-D, adjust its volume, pitch, fade distances and directional cone, and stop
//! it — all without linking to FMOD. The native FMOD access points in this
//! header are not usable through the generated bindings and are intentionally
//! out of scope.
//!
//! Playback is started with
//! [`SoundChannel::play`](crate::sound::SoundChannel::play), which returns an
//! RAII [`SoundChannel`](crate::sound::SoundChannel) handle. The PCM data is
//! shared, not copied: the handle keeps an [`Rc`](std::rc::Rc) clone of the
//! caller's buffer alive for as long as X-Plane could read it, which also makes
//! the bytes impossible to mutate while any play is live. The same buffer can
//! back any number of plays by cloning the `Rc`.
//!
//! # Example
//! ```no_run
//! use std::rc::Rc;
//! use xplm::sound::{AudioBus, AudioFormat, PlayOptions, SoundChannel, Vector3};
//!
//! // 0.1 s of 16-bit mono silence at 8 kHz... imagine a sine wave here.
//! let samples: Vec<u8> = vec![0u8; 8000 * 2 / 10];
//! let buffer = Rc::new(samples);
//!
//! let opts = PlayOptions {
//!     format: AudioFormat::Pcm16,
//!     sample_rate_hz: 8000,
//!     channels: 1,
//!     looped: false,
//! };
//! if let Some(mut channel) = SoundChannel::play(Rc::clone(&buffer), AudioBus::Ui, &opts, None)
//! {
//!     channel.set_fade_distance(5.0, 200.0).ok();
//!     channel.set_position(Vector3::default(), Vector3::default()).ok();
//!     // Playback is stopped when the handle is dropped.
//! }
//! ```

use std::cell::{Cell, RefCell};
use std::os::raw::{c_int, c_void};
use std::rc::Rc;

use xplm_sys;

use crate::internal::SameThread;

/// The type of audio being played — the part of the simulated environment the
/// audio belongs to, i.e. the output bus it is routed onto.
///
/// Note that COM1, COM2, Pilot and GND exist in a different FMOD bank than the
/// rest and may be loaded/unloaded independently of it.
#[repr(i32)]
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum AudioBus {
    /// Incoming speech on COM1.
    RadioCom1 = xplm_sys::xplm_AudioRadioCom1 as i32,
    /// Incoming speech on COM2.
    RadioCom2 = xplm_sys::xplm_AudioRadioCom2 as i32,
    /// Pilot's own speech.
    RadioPilot = xplm_sys::xplm_AudioRadioPilot as i32,
    /// Copilot's own speech.
    RadioCopilot = xplm_sys::xplm_AudioRadioCopilot as i32,
    /// Aircraft sounds as heard from outside.
    ExteriorAircraft = xplm_sys::xplm_AudioExteriorAircraft as i32,
    /// Environmental sounds as heard from outside.
    ExteriorEnv = xplm_sys::xplm_AudioExteriorEnvironment as i32,
    /// Exterior sounds without processing applied.
    ExteriorUnproc = xplm_sys::xplm_AudioExteriorUnprocessed as i32,
    /// Cockpit-interior sounds.
    Interior = xplm_sys::xplm_AudioInterior as i32,
    /// User interface sounds.
    Ui = xplm_sys::xplm_AudioUI as i32,
    /// Dedicated ground vehicle cable.
    Ground = xplm_sys::xplm_AudioGround as i32,
    /// Master bus. Not normally to be used directly.
    Master = xplm_sys::xplm_Master as i32,
}

impl AudioBus {
    fn as_xplm(self) -> xplm_sys::XPLMAudioBus {
        self as xplm_sys::XPLMAudioBus
    }
}

/// PCM sample format of a played buffer. Only PCM16 is defined by the SDK's
/// stub types.
#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    /// Signed 16-bit little-endian PCM.
    Pcm16,
}

impl AudioFormat {
    fn as_xplm(self) -> xplm_sys::FMOD_SOUND_FORMAT {
        match self {
            AudioFormat::Pcm16 => xplm_sys::FMOD_SOUND_FORMAT_PCM16 as xplm_sys::FMOD_SOUND_FORMAT,
        }
    }
}

/// A 3-D vector, used for sound position, velocity and orientation in local
/// (OpenGL-style) coordinates.
///
/// This is [`crate::geometry::Vector3`] re-exported for convenience, so
/// `xplm::sound::Vector3` and `xplm::geometry::Vector3` name the same type.
pub use crate::geometry::Vector3;

/// Marshals a [`Vector3`] into FMOD's representation. X-Plane reads the result
/// by pointer, so callers keep it in a mutable local.
fn fmod_vector(value: Vector3<f32>) -> xplm_sys::FMOD_VECTOR {
    xplm_sys::FMOD_VECTOR {
        x: value.x,
        y: value.y,
        z: value.z,
    }
}

/// Errors returned by playback operations.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum SoundError {
    /// Pass-through FMOD status; the code comes straight from FMOD and is
    /// opaque to this wrapper (`0` is success and never surfaces as an error).
    #[error("FMOD error {raw}")]
    Fmod { raw: c_int },
    /// The sound channel is no longer alive (finished or stopped); the
    /// operation was refused.
    #[error("sound channel is no longer alive")]
    Closed,
}

fn map_fmod(status: xplm_sys::FMOD_RESULT) -> Result<(), SoundError> {
    if status == xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT {
        Ok(())
    } else {
        Err(SoundError::Fmod { raw: status })
    }
}

/// Called at most once when a sound finishes: normal completion, being
/// stopped, or a playback failure (`Err` carries the FMOD status code).
pub trait SoundComplete: 'static {
    fn complete(&mut self, result: Result<(), SoundError>);
}

impl<F> SoundComplete for F
where
    F: 'static + FnMut(Result<(), SoundError>),
{
    fn complete(&mut self, result: Result<(), SoundError>) {
        self(result)
    }
}

/// Per-playback state shared between the handle and the self-owned completion
/// slot handed to X-Plane as the callback refcon.
///
/// The slot (a leaked `Box<Rc<PlaybackState>>`) is reclaimed by the
/// completion trampoline, so the state — and the user callback closure — stay
/// valid even when X-Plane delivers the completion after the handle was
/// dropped (which `stop()` guarantees can happen). If the callback never
/// arrives (plugin unloaded with a sound in flight) the slot leaks, bounded
/// by one small allocation per unfinished play.
struct PlaybackState {
    /// False once the channel is dead (finished, stopped, or failed).
    alive: Cell<bool>,
    /// Taken before the user callback runs, so the closure can only ever run
    /// once even if the SDK delivered more than once.
    complete: RefCell<Option<Box<dyn SoundComplete>>>,
}

/// Parameters describing an in-memory PCM buffer passed to
/// [`SoundChannel::play`].
#[derive(Debug, Clone)]
pub struct PlayOptions {
    /// Sample format of the buffer.
    pub format: AudioFormat,
    /// Sample rate in Hz.
    pub sample_rate_hz: i32,
    /// Number of channels: 1 for mono, 2 for stereo.
    pub channels: i32,
    /// Whether playback should loop until stopped.
    pub looped: bool,
}

/// Handle to a playing sound.
///
/// The handle owns the playback: dropping it (or calling [`SoundChannel::stop`])
/// stops the sound. A playback is *alive* until it finishes, fails, or is
/// stopped; once dead, all operations on the handle are refused with
/// [`SoundError::Closed`] and the handle no longer touches the (now invalid)
/// underlying FMOD channel.
///
/// Not `Send`: all sound operations are main-thread only.
pub struct SoundChannel {
    /// The FMOD channel; only valid while `state.alive` is true.
    ptr: *mut xplm_sys::FMOD_CHANNEL,
    /// Shared PCM data. The SDK reads our pointer when playback starts (next
    /// frame) and possibly while streaming, so the handle holds a strong
    /// reference; while that exists, no one can obtain `&mut` access to the
    /// `Vec` contents (`Rc::get_mut` requires sole ownership), which is what
    /// keeps the bytes immutable for the playback's whole lifetime.
    _buffer: Rc<Vec<u8>>,
    /// Liveness/user-callback state; also referenced by the completion slot
    /// handed to X-Plane, so outliving this handle is safe.
    state: Rc<PlaybackState>,
    // Debug-build guard: stopping a channel reaches X-Plane, which is main-thread
    // only. See `internal::SameThread`.
    created_on: SameThread,
}

impl SoundChannel {
    /// Start playing an in-memory PCM buffer on `bus`, optionally notifying
    /// `complete` once the playback dies (completion, failure, or stop).
    ///
    /// The buffer is *shared*, not copied: the handle keeps an `Rc` clone for
    /// as long as X-Plane could read it, so one `Rc<Vec<u8>>` can cheaply back
    /// any number of plays and survives the caller dropping their own
    /// references.
    ///
    /// The sound does not start instantly: X-Plane begins it on the next
    /// sound-system refresh (typically the start of the next frame), which
    /// allows positioning it (see [`SoundChannel::set_position`]) before the
    /// first sample is heard.
    ///
    /// If `complete` is provided, X-Plane calls it at most once — on normal
    /// completion, playback failure, or when the sound is stopped (including
    /// via dropping the handle). Delivery can arrive after the handle is gone;
    /// the closure then still runs, as its state is kept alive independently
    /// until delivered.
    ///
    /// Returns `None` if the SDK could not start the playback (it returned a
    /// null channel). In that case `complete` is never called and the buffer
    /// is released immediately.
    pub fn play(
        buffer: Rc<Vec<u8>>,
        bus: AudioBus,
        opts: &PlayOptions,
        complete: Option<Box<dyn SoundComplete>>,
    ) -> Option<SoundChannel> {
        let state = Rc::new(PlaybackState {
            alive: Cell::new(true),
            complete: RefCell::new(complete),
        });
        // Self-owned completion slot: X-Plane reclaims it through the
        // callback, keeping the state valid even if the handle drops first.
        let slot = Box::into_raw(Box::new(Rc::clone(&state)));

        let ptr = unsafe {
            xplm_sys::XPLMPlayPCMOnBus(
                buffer.as_ptr() as *mut c_void,
                buffer.len() as c_int,
                opts.format.as_xplm(),
                opts.sample_rate_hz as c_int,
                opts.channels as c_int,
                opts.looped as c_int,
                bus.as_xplm(),
                Some(pcm_complete_callback),
                slot as *mut c_void,
            )
        };
        if ptr.is_null() {
            // The SDK did not schedule the playback: reclaim the slot and
            // drop `state`/`buffer` here; `complete` is never called.
            unsafe {
                drop(Box::from_raw(slot));
            }
            return None;
        }

        Some(SoundChannel {
            ptr,
            _buffer: buffer,
            state,
            created_on: SameThread::capture(),
        })
    }

    /// Stop playing the sound. If a completion callback was provided, X-Plane
    /// will call it (normally with `Ok(())`). After this the playback is dead
    /// and the handle is inert. Idempotent: stopping an already-dead channel
    /// succeeds without any further effect.
    pub fn stop(&mut self) -> Result<(), SoundError> {
        if !self.is_alive() {
            return Ok(());
        }
        // Mark dead before crossing into the SDK: the completion callback may
        // fire from here and must not see the channel as alive.
        self.state.alive.set(false);
        self.created_on
            .assert_same("sound::SoundChannel (XPLMStopAudio)");
        let status = unsafe { xplm_sys::XPLMStopAudio(self.ptr) };
        map_fmod(status)
    }

    /// Whether the sound is still playing (or waiting to start).
    pub fn is_alive(&self) -> bool {
        self.state.alive.get()
    }

    /// Move the sound to a specific location in local coordinates, with a
    /// velocity. This will set the sound to 3-D if it is not already.
    pub fn set_position(
        &self,
        position: Vector3<f32>,
        velocity: Vector3<f32>,
    ) -> Result<(), SoundError> {
        self.check_alive()?;
        let mut position = fmod_vector(position);
        let mut velocity = fmod_vector(velocity);
        map_fmod(unsafe { xplm_sys::XPLMSetAudioPosition(self.ptr, &mut position, &mut velocity) })
    }

    /// Set the minimum and maximum fade (attenuation) distances, in meters.
    /// Negative values for both set a 3-D sound back to 2-D.
    pub fn set_fade_distance(&self, min: f32, max: f32) -> Result<(), SoundError> {
        self.check_alive()?;
        map_fmod(unsafe { xplm_sys::XPLMSetAudioFadeDistance(self.ptr, min, max) })
    }

    /// Set the source volume. 0.0 to 1.0 is normal; values above 1.0
    /// artificially amplify the sound. Use this for source volume changes,
    /// not for distance fading (see [`SoundChannel::set_fade_distance`]).
    pub fn set_volume(&self, volume: f32) -> Result<(), SoundError> {
        self.check_alive()?;
        map_fmod(unsafe { xplm_sys::XPLMSetAudioVolume(self.ptr, volume) })
    }

    /// Change the current pitch of the sound, in Hz.
    pub fn set_pitch(&self, pitch_hz: f32) -> Result<(), SoundError> {
        self.check_alive()?;
        map_fmod(unsafe { xplm_sys::XPLMSetAudioPitch(self.ptr, pitch_hz) })
    }

    /// Set a directional cone on the sound. The orientation vector is in
    /// local coordinates. This will set the sound to 3-D if it is not already.
    pub fn set_cone(
        &self,
        inside_angle_deg: f32,
        outside_angle_deg: f32,
        outside_volume: f32,
        orientation: Vector3<f32>,
    ) -> Result<(), SoundError> {
        self.check_alive()?;
        let mut orientation = fmod_vector(orientation);
        map_fmod(unsafe {
            xplm_sys::XPLMSetAudioCone(
                self.ptr,
                inside_angle_deg,
                outside_angle_deg,
                outside_volume,
                &mut orientation,
            )
        })
    }

    fn check_alive(&self) -> Result<(), SoundError> {
        if self.is_alive() {
            Ok(())
        } else {
            Err(SoundError::Closed)
        }
    }
}

impl Drop for SoundChannel {
    fn drop(&mut self) {
        // Stopping is required to invalidate the FMOD channel; an already
        // dead playback does nothing. A pending completion callback stays
        // valid after this drop: the completion slot owns its own state
        // reference until X-Plane delivers it.
        let _ = self.stop();
    }
}

unsafe extern "C" fn pcm_complete_callback(in_refcon: *mut c_void, status: xplm_sys::FMOD_RESULT) {
    // Reclaim the slot allocated by `SoundChannel::play`. X-Plane promises to
    // call the callback at most once per sound, so this happens exactly once;
    // it may arrive after the `SoundChannel` handle was dropped, which is
    // precisely why the slot owns its own state reference.
    let slot = unsafe { Box::from_raw(in_refcon as *mut Rc<PlaybackState>) };
    let state: &PlaybackState = &slot;
    state.alive.set(false);
    // `take()` makes user-callback delivery exactly-once even in the face of
    // a hypothetical duplicate call with the same (still borrowed) slot. Bind
    // through `let` so the RefCell borrow ends before the user callback runs.
    let complete = state.complete.borrow_mut().take();
    if let Some(mut complete) = complete {
        complete.complete(map_fmod(status));
    }
    // `slot` drops here, releasing its state reference.
}

#[cfg(test)]
#[allow(non_snake_case)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Mutex;

    // ---- FFI stubs -------------------------------------------------------
    // Definitions for the XPLM symbols referenced by this module, so the
    // test binary links; behavior is scripted via the statics below.

    static FAKE_CHANNEL: i32 = 0;
    static PLAY_CALLS: AtomicUsize = AtomicUsize::new(0);
    static FAIL_NEXT_PLAY: AtomicBool = AtomicBool::new(false);
    static STOP_CALLS: AtomicUsize = AtomicUsize::new(0);
    static VOLUME_CALLS: AtomicUsize = AtomicUsize::new(0);
    /// (buffer pointer, buffer length, completion callback, refcon) of the
    /// most recent XPLMPlayPCMOnBus call.
    static LAST_PLAY: Mutex<Option<(usize, usize, xplm_sys::XPLMPCMComplete_f, usize)>> =
        Mutex::new(None);

    #[no_mangle]
    pub unsafe extern "C" fn XPLMPlayPCMOnBus(
        audio_buffer: *mut c_void,
        buffer_size: c_int,
        _sound_format: xplm_sys::FMOD_SOUND_FORMAT,
        _freq_hz: c_int,
        _num_channels: c_int,
        _loop_: c_int,
        _audio_type: xplm_sys::XPLMAudioBus,
        in_callback: xplm_sys::XPLMPCMComplete_f,
        in_refcon: *mut c_void,
    ) -> *mut xplm_sys::FMOD_CHANNEL {
        PLAY_CALLS.fetch_add(1, Ordering::SeqCst);
        if FAIL_NEXT_PLAY.swap(false, Ordering::SeqCst) {
            return std::ptr::null_mut();
        }
        *LAST_PLAY.lock().unwrap() = Some((
            audio_buffer as usize,
            buffer_size as usize,
            in_callback,
            in_refcon as usize,
        ));
        std::ptr::addr_of!(FAKE_CHANNEL) as *mut xplm_sys::FMOD_CHANNEL
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMStopAudio(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
    ) -> xplm_sys::FMOD_RESULT {
        STOP_CALLS.fetch_add(1, Ordering::SeqCst);
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetAudioPosition(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
        _position: *mut xplm_sys::FMOD_VECTOR,
        _velocity: *mut xplm_sys::FMOD_VECTOR,
    ) -> xplm_sys::FMOD_RESULT {
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetAudioFadeDistance(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
        _min_fade_distance: f32,
        _max_fade_distance: f32,
    ) -> xplm_sys::FMOD_RESULT {
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetAudioVolume(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
        _source_volume: f32,
    ) -> xplm_sys::FMOD_RESULT {
        VOLUME_CALLS.fetch_add(1, Ordering::SeqCst);
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetAudioPitch(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
        _audio_pitch_hz: f32,
    ) -> xplm_sys::FMOD_RESULT {
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    #[no_mangle]
    pub unsafe extern "C" fn XPLMSetAudioCone(
        _fmod_channel: *mut xplm_sys::FMOD_CHANNEL,
        _inside_angle: f32,
        _outside_angle: f32,
        _outside_volume: f32,
        _orientation: *mut xplm_sys::FMOD_VECTOR,
    ) -> xplm_sys::FMOD_RESULT {
        xplm_sys::FMOD_OK as xplm_sys::FMOD_RESULT
    }

    // ---- Tests -----------------------------------------------------------

    #[test]
    fn enum_values_match_sdk() {
        assert_eq!(
            AudioBus::RadioCom1 as i32,
            xplm_sys::xplm_AudioRadioCom1 as i32
        );
        assert_eq!(
            AudioBus::RadioCom2 as i32,
            xplm_sys::xplm_AudioRadioCom2 as i32
        );
        assert_eq!(
            AudioBus::RadioPilot as i32,
            xplm_sys::xplm_AudioRadioPilot as i32
        );
        assert_eq!(
            AudioBus::RadioCopilot as i32,
            xplm_sys::xplm_AudioRadioCopilot as i32
        );
        assert_eq!(
            AudioBus::ExteriorAircraft as i32,
            xplm_sys::xplm_AudioExteriorAircraft as i32
        );
        assert_eq!(
            AudioBus::ExteriorEnv as i32,
            xplm_sys::xplm_AudioExteriorEnvironment as i32
        );
        assert_eq!(
            AudioBus::ExteriorUnproc as i32,
            xplm_sys::xplm_AudioExteriorUnprocessed as i32
        );
        assert_eq!(
            AudioBus::Interior as i32,
            xplm_sys::xplm_AudioInterior as i32
        );
        assert_eq!(AudioBus::Ui as i32, xplm_sys::xplm_AudioUI as i32);
        assert_eq!(AudioBus::Ground as i32, xplm_sys::xplm_AudioGround as i32);
        assert_eq!(AudioBus::Master as i32, xplm_sys::xplm_Master as i32);
        assert_eq!(
            AudioFormat::Pcm16.as_xplm(),
            xplm_sys::FMOD_SOUND_FORMAT_PCM16 as xplm_sys::FMOD_SOUND_FORMAT
        );
        assert_eq!(AudioFormat::Pcm16.as_xplm(), 2);
    }

    #[test]
    fn error_mapping() {
        assert_eq!(map_fmod(0), Ok(()));
        assert_eq!(map_fmod(7), Err(SoundError::Fmod { raw: 7 }));
        assert_eq!(
            SoundError::Closed.to_string(),
            "sound channel is no longer alive"
        );
        assert_eq!(SoundError::Fmod { raw: 7 }.to_string(), "FMOD error 7");
    }

    fn pcm16_sine(seconds: f32, sample_rate: i32) -> Vec<u8> {
        let frames = (seconds * sample_rate as f32) as usize;
        let mut bytes = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let sample = (i as f32 * 0.05).sin() * i16::MAX as f32;
            bytes.extend_from_slice(&(sample as i16).to_le_bytes());
        }
        bytes
    }

    #[test]
    fn buffer_sharing_and_lifecycle() {
        // NOTE: single test on purpose; the FFI stub statics are process-wide.
        let opts = PlayOptions {
            format: AudioFormat::Pcm16,
            sample_rate_hz: 8000,
            channels: 1,
            looped: true,
        };
        let buffer = Rc::new(pcm16_sine(0.1, 8000));
        let data_ptr = buffer.as_ptr() as usize;

        // Completion observer.
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let last_ok = std::sync::Arc::new(Mutex::new(None));
        let calls_cb = std::sync::Arc::clone(&calls);
        let last_ok_cb = std::sync::Arc::clone(&last_ok);
        let complete: Box<dyn SoundComplete> = Box::new(move |result: Result<(), SoundError>| {
            calls_cb.fetch_add(1, Ordering::SeqCst);
            *last_ok_cb.lock().unwrap() = Some(result.is_ok());
        });

        // Play two channels from clones of the same Rc: zero-copy sharing.
        // ch1 carries the completion observer; ch2 has none.
        let mut ch1 = SoundChannel::play(
            Rc::clone(&buffer),
            AudioBus::ExteriorEnv,
            &opts,
            Some(complete),
        )
        .expect("stub play should succeed");
        let (ptr1, len1, cb1, refcon1) =
            LAST_PLAY.lock().unwrap().take().expect("ch1 play recorded");
        let ch2 = SoundChannel::play(Rc::clone(&buffer), AudioBus::Ui, &opts, None)
            .expect("stub play should succeed");
        let (ptr2, len2, _cb2, refcon2) =
            LAST_PLAY.lock().unwrap().take().expect("ch2 play recorded");
        assert_eq!(ptr1, data_ptr, "SDK must read the shared buffer");
        assert_eq!(ptr2, data_ptr, "both plays must share the same bytes");
        assert_eq!(len1, buffer.len());
        assert_eq!(len2, buffer.len());
        // Two handle clones plus the caller's, exactly.
        assert_eq!(Rc::strong_count(&buffer), 3);

        // Live setters reach the SDK.
        let volumes_before = VOLUME_CALLS.load(Ordering::SeqCst);
        assert_eq!(ch1.set_volume(0.5), Ok(()));
        assert_eq!(VOLUME_CALLS.load(Ordering::SeqCst), volumes_before + 1);
        assert!(ch1.is_alive());

        // Stop kills exactly once; the FMOD channel is never touched again.
        let stops_before = STOP_CALLS.load(Ordering::SeqCst);
        assert_eq!(ch1.stop(), Ok(()));
        assert_eq!(STOP_CALLS.load(Ordering::SeqCst), stops_before + 1);
        assert!(!ch1.is_alive());
        assert_eq!(ch1.stop(), Ok(()));
        assert_eq!(ch1.set_volume(0.25), Err(SoundError::Closed));
        assert_eq!(
            ch1.set_position(Vector3::default(), Vector3::default()),
            Err(SoundError::Closed)
        );
        assert_eq!(
            ch1.set_cone(0.0, 90.0, 0.3, Vector3::default()),
            Err(SoundError::Closed)
        );
        drop(ch1);
        assert_eq!(STOP_CALLS.load(Ordering::SeqCst), stops_before + 1);

        // The SDK still delivers ch1's completion after the stop (per the
        // header, the callback fires even for stopped sounds): the
        // self-owned slot keeps the state valid across the handle's drop,
        // the user callback runs exactly once, and the slot is reclaimed by
        // the delivery (X-Plane promises at most one call per sound).
        let cb1 = cb1.expect("completion callback registered with the stub");
        unsafe { cb1(refcon1 as *mut c_void, 0) };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(*last_ok.lock().unwrap(), Some(true));

        // ch2 (no observer): a completion with an error status marks it dead
        // without any user callback; dropping it must not stop it again.
        unsafe { cb1(refcon2 as *mut c_void, 3) };
        assert!(!ch2.is_alive());
        assert_eq!(ch2.set_volume(1.0), Err(SoundError::Closed));
        assert_eq!(calls.load(Ordering::SeqCst), 1, "ch2 has no observer");
        let stops_before = STOP_CALLS.load(Ordering::SeqCst);
        drop(ch2);
        assert_eq!(STOP_CALLS.load(Ordering::SeqCst), stops_before);

        // All handles released their clones; only the caller's remains, and
        // the bytes never moved.
        assert_eq!(Rc::strong_count(&buffer), 1);
        assert_eq!(buffer.as_ptr() as usize, data_ptr);

        // A failing play returns None immediately (no channel, no callback,
        // and the buffer clone is released right away).
        FAIL_NEXT_PLAY.store(true, Ordering::SeqCst);
        let failed = SoundChannel::play(Rc::clone(&buffer), AudioBus::Ui, &opts, None);
        assert!(failed.is_none());
        assert_eq!(Rc::strong_count(&buffer), 1);
    }
}
