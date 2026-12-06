extern crate xplm;

use std::f32::consts::PI;
use std::rc::Rc;

use xplm::flight_loop::{FlightLoop, FlightLoopCallback, LoopState};
use xplm::plugin::{Plugin, PluginInfo};
use xplm::sound::{
    AudioBus, AudioFormat, PlayOptions, SoundChannel, SoundComplete, SoundError, Vector3,
};
use xplm::{debugln, xplane_plugin};

const SAMPLE_RATE: i32 = 8000;

/// Generates a 0.15 s mono PCM16 sine-wave "beep" buffer, shared so plays can
/// reuse it without copying.
fn beep_buffer() -> Rc<Vec<u8>> {
    let frames = (SAMPLE_RATE as f32 * 0.15) as usize;
    let mut bytes = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / SAMPLE_RATE as f32;
        let sample = (t * 440.0 * 2.0 * PI).sin() * i16::MAX as f32 * 0.3;
        bytes.extend_from_slice(&(sample as i16).to_le_bytes());
    }
    Rc::new(bytes)
}

/// Plays the looped beep, orbits it around for a couple of seconds, then stops
/// it (via dropping the channel) and deactivates the loop.
struct Beeper {
    channel: Option<SoundChannel>,
    ticks: u32,
}

impl FlightLoopCallback for Beeper {
    fn flight_loop(&mut self, state: &mut LoopState) {
        let Some(channel) = self.channel.as_mut() else {
            state.deactivate();
            return;
        };
        self.ticks += 1;

        // Orbit the sound source in front of the cockpit.
        let angle = self.ticks as f32 * 0.05;
        let position = Vector3 {
            x: 5.0 + 2.0 * angle.cos(),
            y: 1.5 + angle.sin(),
            z: -10.0,
        };
        // Modulate the pitch a little while it orbits.
        let pitch = 440.0 + 40.0 * (angle * 3.0).sin();
        if channel.set_position(position, Vector3::default()).is_err()
            || channel.set_pitch(pitch).is_err()
        {
            debugln!("[sound] Beep ended unexpectedly; stopping orbit.");
            self.channel = None;
            state.deactivate();
            return;
        }

        // Stop after roughly two seconds (we are called every flight loop).
        if self.ticks >= 120 {
            debugln!("[sound] Stopping beep after {} loops.", self.ticks);
            // Dropping the channel stops playback; X-Plane then delivers the
            // completion callback we registered in `start()`.
            self.channel = None;
            state.deactivate();
        }
    }
}

struct SoundPlugin {
    _flight_loop: FlightLoop,
}

impl Plugin for SoundPlugin {
    type Error = std::convert::Infallible;

    fn start() -> Result<Self, Self::Error> {
        let buffer = beep_buffer();
        let opts = PlayOptions {
            format: AudioFormat::Pcm16,
            sample_rate_hz: SAMPLE_RATE,
            channels: 1,
            looped: true,
        };

        // Note the `Rc::clone`: X-Plane reads our buffer when playback starts
        // on the next frame; the handle (and later the completion slot) keeps
        // it alive, so we can hand over our own last reference right away.
        let complete: Box<dyn SoundComplete> =
            Box::new(|result: Result<(), SoundError>| match result {
                Ok(()) => debugln!("[sound] Beep playback completed."),
                Err(e) => debugln!("[sound] Beep playback failed: {}", e),
            });
        let channel = SoundChannel::play(
            Rc::clone(&buffer),
            AudioBus::ExteriorEnv,
            &opts,
            Some(complete),
        );
        if let Some(channel) = &channel {
            // Fade between 5 m (full volume) and 200 m (silent).
            channel.set_fade_distance(5.0, 200.0).ok();
        } else {
            debugln!("[sound] Failed to start beep playback.");
        }

        let mut flight_loop = FlightLoop::new(Beeper { channel, ticks: 0 });
        flight_loop.schedule_immediate();

        Ok(SoundPlugin {
            _flight_loop: flight_loop,
        })
    }

    fn info(&self) -> PluginInfo {
        PluginInfo {
            name: String::from("Rust XPLM Sound Example"),
            signature: String::from("org.samcrow.xplm.examples.sound"),
            description: String::from(
                "Plays an orbiting 3-D sine-wave beep through X-Plane's audio system",
            ),
        }
    }
}

xplane_plugin!(SoundPlugin);
