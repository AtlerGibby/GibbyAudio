use bevy::{audio::{AddAudioSource, Source}, math::ops, prelude::*, reflect::TypePath
};

use std::num::NonZero;

use core::time::Duration;


// This struct usually contains the data for the audio being played.
// This is where data read from an audio file would be stored, for example.
// This allows the type to be registered as an asset.
#[derive(Asset, TypePath)]
struct SineAudio {
    frequency: f32,
}

// This decoder is responsible for playing the audio,
// and so stores data about the audio being played.
struct SineDecoder {
    current_channel: i32,
    // how far along one period the wave is (between 0 and 1)
    current_progress: f32,
    // how much we move along the period every frame
    progress_per_frame: f32,
    // how long a period is
    period: f32,
    sample_rate: u32,
}

impl SineDecoder {
    fn new(frequency: f32) -> Self {
        // standard sample rate for most recordings
        let sample_rate = 44_100;
        SineDecoder {
            current_channel: 0,
            current_progress: 0.,
            progress_per_frame: frequency / sample_rate as f32,
            period: std::f32::consts::PI * 2.,
            sample_rate: sample_rate,
        }
    }
}

// The decoder must implement iterator so that it can implement `Decodable`.
impl Iterator for SineDecoder {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.current_channel > 7 {
            self.current_channel = 0;
        }

        let channel_to_test = 2;
        // 0 = Front Left
        // 1 = Front Right
        // 2 = Center
        // 3 = Subwoofer
        // 4 = Rear Left
        // 5 = Rear Right
        // 6 = Surround Left
        // 7 = Surround Right

        if self.current_channel == channel_to_test {
            self.current_progress += self.progress_per_frame;
            // we loop back round to 0 to avoid floating point inaccuracies
            self.current_progress %= 1.;
            self.current_channel += 1;
            Some(ops::sin(self.period * self.current_progress))
        }
        else {
            self.current_channel += 1;
            Some(0.0)
        }
    }
}

// `Source` is what allows the audio source to be played by bevy.
// This trait provides information on the audio.
impl Source for SineDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(8).unwrap()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(self.sample_rate).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

// Finally `Decodable` can be implemented for our `SineAudio`.
impl Decodable for SineAudio {
    type Decoder = SineDecoder;
    //type DecoderItem =  <SineDecoder as Iterator>::Item;

    fn decoder(&self) -> Self::Decoder {
        SineDecoder::new(self.frequency)
    }
}

/// A plugin that uses the Bevy Decodable sine wave example to demonstarte multiple channels.
/// Lower the Master Bus volume to 0 in Gibby Audio to hear this plugin on its own.
pub struct SineDecodablePlugin;

impl Plugin for SineDecodablePlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<SineAudio>();
        app.add_systems(Startup, setup);
    }
}

fn setup(mut assets: ResMut<Assets<SineAudio>>, mut commands: Commands) {
    // add a `SineAudio` to the asset server so that it can be played
    let audio_handle = assets.add(SineAudio {
        frequency: 440., // this is the frequency of A4
    });
    commands.spawn(AudioPlayer(audio_handle));
}