use bevy::{
    audio::{AddAudioSource, Source, ChannelCount, SampleRate}, 
    prelude::*, 
    reflect::TypePath
};

use symphonia::core::{codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions}, formats::{FormatReader}};
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::audio::{
    Channels, 
    SampleBuffer};

use core::time::Duration;
use std::thread;
//use bevy::tasks::{AsyncComputeTaskPool, IoTaskPool, Task};
use bevy::platform::collections::HashMap;
use crossbeam_channel::{Receiver, Sender};
use rand::{RngExt};

use crate::game::camera_controller::CameraController;

pub mod gibby_audio_processor;

pub const BUFFER_SIZE : usize = 4096;
pub const AUDIO_PROCESSOR_THREAD_COUNT : usize = 4;

pub const DEBUG_NEW_RESOURCES : bool = true;
pub const DEBUG_GATHER_UNUSED_RESOURCES : bool = true;

/// Stores predecoded audio samples.
#[derive(Resource, Default)]
pub struct AudioSamples {
    data: Vec<f32>,
    channels: u8,
    rate: u32,
    name: String,
}

/// Used when decoding audio samples in realtime.
#[derive(Resource)]
pub struct AudioDecoder {
    decoder: Box<dyn Decoder>,
    format: Box<dyn FormatReader>,
    channels: u8,
    rate: u32,
    track: u32,
    sample_count: u32,
}

/// Tracks what emitters and samples are stored on each audio processor
#[derive(Resource, Default)]
struct AudioProcessorData {
    audio_processor_count: u8,
    audio_processor_emitters: Vec<Vec<u64>>,
    audio_processor_samples: Vec<Vec<usize>>,
}

/// Collection of all peristent audio resources. For each sender, an audio processor holds a reciever and vice versa.
#[derive(Resource, Default)]
pub struct GibbyAudioResources {
    emitter_update_senders: Vec<Sender<AudioEmitterInfo>>,//HashMap<u64, Sender<AudioEmitterInfo>>,
    emitter_add_senders: Vec<Sender<AudioEmitterInfo>>,//HashMap<u64,Sender<AudioEmitterInfo>>,
    emitter_remove_senders: Vec<Sender<u64>>,//HashMap<u64,Sender<&u64>>,
    emitter_position_senders: Vec<Sender<(u64, Vec3)>>,
    listener_position_senders: Vec<Sender<(Vec3, Vec3, Vec3, Vec3)>>,
    bus_update_senders: Vec<Sender<AudioBusInfo>>,
    bus_add_senders: Vec<Sender<AudioBusInfo>>,
    bus_remove_senders: Vec<Sender<u8>>,
    new_audio_asset_senders: Vec<Sender<(u64, Vec<f32>, u8, u32)>>,
    new_audio_decoder_senders: Vec<Sender<(u64, Option<AudioDecoder>)>>,
    start_senders: Vec<Sender<bool>>,
    completion_receivers: Vec<Receiver<[f32; BUFFER_SIZE]>>,
    reset_senders: Vec<Sender<AudioProcessorClear>>,
    emitter_feedback_receivers: Vec<Receiver<(u64, (bool, f32))>>,
    audio_samples: Vec<AudioSamples>,
    audio_decoders: Vec<Option<AudioDecoder>>,
    audio_decoder_names: Vec<String>,
    new_audio_samples_queue: Vec<(usize, String, String)>,
    new_audio_decoders_queue: Vec<(String, String)>,
    new_audio_bus_queue: Vec<(u8, AudioBusInfo)>,
    new_audio_samples_queue_timeout: u8,
    new_audio_decoders_queue_timeout: u8,
    next_audio_emitter_id: u64,
    audio_processor_connected_check: [bool; 4],
    audio_processor_count: i32,
    update_emitter_audio_resources: bool,
    reset_audio_processors: ResetAudioState
}
impl GibbyAudioResources{
    pub fn reset (&mut self, reset : ResetAudioState){
        self.reset_audio_processors = reset;
    }
}

/// Output of the audio processor.
#[derive(Copy, Clone, PartialEq)]
pub enum AudioProcessorOutputType{
    Stereo,
    Surround
}
impl Default for AudioProcessorOutputType {
    fn default() -> Self { AudioProcessorOutputType::Stereo }
}

/// How audio falls off as the listener moves away.
#[derive(Copy, Clone, PartialEq)]
pub enum AttenuationType{
    Linear,
    Logarithmic
}
impl Default for AttenuationType {
    fn default() -> Self { AttenuationType::Logarithmic }
}

//Equalization Filters: https://webaudio.github.io/Audio-EQ-Cookbook/audio-eq-cookbook.html

#[derive(Copy, Clone)]
pub enum AudioEffect {
    /// Reverb effect. fade = 0.9, comb_filter_feedback = 0.85, all_pass_feedback = 0.5, wet = 1.0, dry = 0.25
    Reverb {fade: f32, comb_filter_feedback: f32, all_pass_feedback: f32, wet: f32, dry:f32},
    /// Repeat an audio sample after a delay that oscillates over time. delay = 32768, input_volume = 0.5, voice_count = 3, oscillation_speed = 0.00001
    Chorus {delay: i32, input_volume: f32, voice_count: u8, oscillation_speed: f32},
    /// Lowers loud sounds and ups quiet sounds. compression_level = 1.0, compression_cap: = 0.95
    Compressor {compression_level: f32, compression_cap: f32},
    /// Repeat an audio sample after a delay that fades out over time. delay = 32768, input_volume = 0.5, voice_count = 3
    Delay {delay: i32, input_volume: f32, voice_count: u8,},
    /// Boosts an audio sample before clamping it back down. multiplier = 5.0, distortion_cap = 0.5
    Distortion {multiplier: f32, distortion_cap: f32},
    /// Slight delay / spread over channels. multiplier = 1.0
    Widen {multiplier: f32},
    /// Change Pitch while retaining tempo. semitones = 1.0
    PitchShifter {semitones: f32},

    /// Multiply audio sample. multiplier = 2.0
    Amplifier {multiplier: f32},
    /// Randomize audio sample. multiplier = 0.01
    Randomize {multiplier: f32},
    /// Round audio sample up; Psuedo quantization. decimal_rounding = 2.0
    Rounding {decimal_rounding: f32},

    /// Lowpass effect. frequency_cutoff = 500.0, q_factor = 0.707
    LowPass {frequency_cutoff: f32, q_factor: f32},
    /// Highpass effect. frequency_cutoff = 500.0, q_factor = 0.707
    HighPass {frequency_cutoff: f32, q_factor: f32},
    /// Allpass effect. frequency_cutoff = 500.0, q_factor = 0.707
    AllPass {frequency_cutoff: f32, q_factor: f32},
    /// Bandpass effect. center_frequency = 500.0, band_width = 1.0
    BandPass {center_frequency: f32, band_width: f32},
    /// Notch effect. center_frequency = 500.0, band_width = 1.0
    Notch {center_frequency: f32, band_width: f32},
    /// Lowshelf effect. shelving_mid_frequency = 500.0, slope = 1.0, db_gain = 3.0
    LowShelf {shelving_mid_frequency: f32, slope: f32, db_gain: f32},
    /// HighShelf effect. shelving_mid_frequency = 500.0, slope = 1.0, db_gain = 3.0
    HighShelf {shelving_mid_frequency: f32, slope: f32, db_gain: f32},
    /// Peaking EQ effect (boosts volume). center_frequency = 500.0, band_width = 1.0, db_gain = 3.0
    PeakingEQ {center_frequency: f32, band_width: f32, db_gain: f32},
}
impl Default for AudioEffect {
    fn default() -> Self { AudioEffect::LowPass{ frequency_cutoff: 500.0, q_factor: 0.707 } }
}

/// How we interpolate between samples. If the playback speed / pitch is shifted, we will be slightly between samples.
#[derive(Copy, Clone, PartialEq)]
pub enum SampleInterpolation{
    Floor,
    Ceil,
    Round,
    Lerp,
    Slerp,
    Cubic
}
impl Default for SampleInterpolation {
    fn default() -> Self { SampleInterpolation::Lerp }
}

/// Output of the audio bus. The 0th bus will Determine the AudioProcessorOutputType. LR = Stereo, everything else = Surround.
#[derive(Copy, Clone, PartialEq)]
pub enum AudioBusOutputType{
    LR,
    LRCSW,
    LRCSWSideLR,
    LRCSWSideLRRearLR
}
impl Default for AudioBusOutputType {
    fn default() -> Self { AudioBusOutputType::LR }
}

/// Method for resetting.
#[derive(Copy, Clone, PartialEq)]
pub enum ResetAudioState{
    /// The Default state.
    NoReset,
    /// Resets Audio processors, clearing everything from them including all emitters, busses, and resources. All
    /// AudioEmitter componenets get removed as well. Usefull for when loading another level for example.
    ResetFull,
    /// Only remove emitters and resources from audio processors. After reording emitters and resources, we restore
    /// them to the audio processors. Audio busses are preserved. This is probably the most usefull reset state that interupts
    /// the least.
    PartialResetAndRestore,
    /// Resets Audio processors, clearing everything from them including all emitters, busses, and resources. After reording
    /// emitters and resources, we restore them to the audio processors. Usefull if you want to get rid of all extra audio busses
    /// but otherwise is similiar to 'PartialResetAndRestore'.
    ResetAndRestore,
}
impl Default for ResetAudioState {
    fn default() -> Self { ResetAudioState::NoReset }
}

/// Sent to the audio processor when resetting to tell the audio processors what to do.
#[derive(Copy, Clone, PartialEq)]
pub enum AudioProcessorClear{
    Everything,
    UnusedResources
}
impl Default for AudioProcessorClear {
    fn default() -> Self { AudioProcessorClear::Everything }
}


/// An AudioEmitter is what plays audio.
#[derive(Component)]
pub struct AudioEmitter {
    /// What audio processor processes this AudioEmitter.
    pub audio_processor: u8,
    /// All AudioEmitter properties.
    pub info: AudioEmitterInfo,
    /// Mark this AudioEmitter when 'info' is changed so its audio processor can be notified.
    pub update: bool,
}
impl AudioEmitter{
    pub fn play_at_position (&mut self, new_position : f32) {
        self.info.is_playing = true;
        self.info.play_position = new_position;
        self.info.play_position_change = true;
        self.update = true;
    }
    pub fn play_at_position_with_random_pitch_and_volume (&mut self, new_position : f32, 
    min_pitch : f32, max_pitch : f32, min_volume : f32, max_volume : f32,) {
        let mut rng = rand::rng();
        self.info.progress_per_frame = rng.random_range(min_pitch..max_pitch);
        self.info.volume = rng.random_range(min_volume..max_volume);
        self.info.is_playing = true;
        self.info.play_position = new_position;
        self.info.play_position_change = true;
        self.update = true;
    }
    pub fn toggle_pause (&mut self) {
        self.info.is_playing = !self.info.is_playing;
        self.update = true;
    }
    pub fn stop_and_reset (&mut self, ga_resources: &mut ResMut<GibbyAudioResources>) {
        ga_resources.update_emitter_audio_resources = true;
        self.info.is_playing = false;
        self.info.play_position = 0.0;
        self.info.play_position_change = true;
        self.update = true;
    }

    pub fn disconnect_audio_resource (&mut self, ga_resources: &mut ResMut<GibbyAudioResources>) {
        ga_resources.update_emitter_audio_resources = true;
        self.info.res_id = None;
        self.info.res_name = "".to_string();
        self.info.res_id = None;
        self.info.file_name = "".to_string();
        self.info.file_ext = "".to_string();
        self.update = true;
    }
    pub fn set_audio_file (
        &mut self, audio_processor : usize,
        file_name : String,
        file_extension : String,
        start_time : f32,
        play_on_start : bool,
        loopable : bool,
        use_decoder : bool,
        mut ga_resources: &mut ResMut<GibbyAudioResources>
    ) {

        ga_resources.update_emitter_audio_resources = true;
        self.info = new_audio_emitter_info(
            &mut ga_resources, 
            audio_processor,
            file_name.clone(),
            file_extension.clone(),
            start_time,
            play_on_start,
            loopable,
            use_decoder);
        self.update = true;
    }

    pub fn set_loopable (&mut self, is_loopable : bool) {
        self.info.loopable = is_loopable;
        self.update = true;
    }

    pub fn remove_or_add_low_pass (&mut self, ga_resources: &mut ResMut<GibbyAudioResources>) {
        ga_resources.update_emitter_audio_resources = true;
        let mut found = 9999;
        for e in self.info.effects.iter().enumerate() {
            if matches!(e.1, AudioEffect::LowPass { .. }) {
                found = e.0;
                break;
            }
        }
        if found == 9999{
            self.info.effects.push(AudioEffect::LowPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        } 
        else {
            self.info.effects.remove(found);
        }
        self.info.effects_vec_change = true;
        self.update = true;
    }

    pub fn remove_or_add_reverb (&mut self, ga_resources: &mut ResMut<GibbyAudioResources>) {
        ga_resources.update_emitter_audio_resources = true;
        let mut found = 9999;
        for e in self.info.effects.iter().enumerate() {
            if matches!(e.1, AudioEffect::Reverb { .. }) {
                found = e.0;
                break;
            }
        }
        if found == 9999{
            self.info.effects.push(AudioEffect::Reverb { fade: 0.9, comb_filter_feedback: 0.85, all_pass_feedback: 0.5, wet: 1.0, dry: 0.25 });
        } 
        else {
            self.info.effects.remove(found);
        }
        self.info.effects_vec_change = true;
        self.update = true;
    }
}

/// Makes finding an AudioEmitter from an ID faster for feedback and deletion. 
#[derive(Resource, Default)]
struct AudioEmitterEntityID {
    ids: HashMap<Entity, (u64, u8)>,
    entities: HashMap<(u64, u8), Entity>
}

#[derive(Default, Clone)]
pub struct AudioEmitterInfo {
    /// Unique identifier on each AudioEmitter. id = number of emitters created.
    pub id: u64,
    /// The id of the resource used. Either audio samples or an audio decoder.
    pub res_id: Option<u64>,
    /// Name of the audio resource. The same as file_name when using audio samples.
    pub res_name: String,
    /// Name of the file where the audio resource comes from.
    pub file_name: String,
    /// The extension for the file where the audio resource comes from. For example, "wav" or "ogg".
    pub file_ext: String,
    /// Use a simplified HRTF effect for this AudioEmitter, when using stereo audio.
    pub hrtf: bool,
    /// Realtime decoding means the resource is an audio decoder. If false, we are using pre-decoded samples.
    pub realtime_decoding: bool,
    /// Set to true when playing, false when not. It is recommended to not set this directly, instead use the functions.
    pub is_playing: bool,
    /// Audio will loop at the end if true.
    pub loopable: bool,
    /// How loud the AudioEmitter is.
    pub volume: f32,
    /// Set this lower to prioritize this emitter above others, and vice versa. Used when there are too many emitters playing.
    pub priority: u8,
    /// Notify the audio processor that the effects vector was added to or removed from.
    pub effects_vec_change: bool,
    /// Notify the audio processor that the play position has been changed.
    pub play_position_change: bool,
    /// Where the play position moves to if it is loopable after reaching the end position.
    pub loop_position: f32,
    /// Where the play position is currently.
    pub play_position: f32,
    /// The position where we begin looping or stopping. If <= 0, the end position is the end of the 
    /// audio resource. Can be set before loop_position, but can't be set after end_position.
    pub end_position: f32,
    /// Playback speed / pitch.
    pub progress_per_frame: f32,
    /// How much to apply spatial panning and attenuation.
    pub spatial_panning: f32,
    /// Pan audio left or right when not spatial panning and using stereo audio. -1 = left, 0 = center, 1 = right.
    pub stereo_panning: f32,
    /// Individually set panning volume on all 8 channels when not spatial panning and using surround audio. 0 = Left, 1 = Right, 2 = Center, 3 = Subwoofer, 4 = RearLeft, 5 = RearRight, 6 = SideLeft, 7 = SideRight.
    pub surround_panning: [f32; 8],
    /// Stength of doppler effect.
    pub doppler: f32,
    /// The attenuation type used by this emitter. Logarithmic by default or Linear.
    pub attenuation: AttenuationType,
    /// Minimum distance for attenuating audio.
    pub attenuation_max: f32,
    /// Maximum distance for attenuating audio. Used with linear attenuation.
    pub attenuation_min: f32,
    /// Cutoff high frequencies to this point as the distance to the listener increases. This is based on attenuation distance settings and only works when below 20500.
    pub high_frequncy_attenuation: f32,
    /// How much of the audio signal gets sent to each bus in the audio processor. If this vector is smaller than the number of busses, than no signal is sent to those extra busses.
    pub send_levels: Vec<f32>,
    /// If using a stereo audio resource, do we use both channels? Setting this to false means we only use the left channel.
    pub process_stereo: bool,
    /// Distance where we automatically stop processing stereo audio when > 0.
    pub process_stereo_distance: f32,
    /// List of audio effects applied to this individual AudioEmitter before going to a bus.
    pub effects: Vec<AudioEffect>,
    /// Methods for interpolating between samples. Floor, Ceil, Round, Lerp by default, Slerp, or Cubic.
    pub sample_interpolation: SampleInterpolation
}

/// An AudioBus recieves data from emitters or other busses on an audio processor to do any
/// final DSP before sending it to another bus or to the MasterDecoder.
#[derive(Component)]
pub struct AudioBus {
    /// What audio processor uses this AudioBus.
    pub audio_processor: u8,
    /// All AudioBus properties.
    pub info: AudioBusInfo,
    /// Mark this AudioBus when 'info' is changed so its audio processor can be notified.
    pub update: bool,
}
impl AudioBus{
    pub fn set_volume (&mut self, new_volume : f32) {
        self.info.volume = new_volume;
        self.update = true;
    }
    pub fn set_stereo_output (&mut self) {
        self.info.output = AudioBusOutputType::LR;
        self.update = true;
    }
    pub fn set_81_surround_output (&mut self) {
        self.info.output = AudioBusOutputType::LRCSWSideLRRearLR;
        self.update = true;
    }
}

#[derive(Default, Clone)]
pub struct AudioBusInfo {
    /// Unique id of this bus on an audio processor. 0 can be seen as the master bus.
    pub id: u8,
    /// What bus to send the result of this bus to. 
    pub send_id: u8,
    /// Volume of this bus.
    pub volume: f32,
    /// Assigned by the audio processor to determine its postion in the bus hierarchy.
    pub hierarchy_level: u8,
    /// What audio channels to process.
    pub output: AudioBusOutputType,
    /// Notify the audio processor that the effects vector was added to or removed from.
    pub effects_vec_change: bool,
    /// List of audio effects applied to audio going through this bus.
    pub effects: Vec<AudioEffect>,
}


/// The ReverbZone assumes you have set up a second bus for reverb and modulates how much audio is sent to
/// that bus and the default bus based on the distance of the listener compared to the inner and outer radius.
#[derive(Component)]
pub struct ReverbZone {
    pub inner_radius: f32,
    pub outer_radius: f32,
    pub reverb_bus: u8,
    pub non_reverb_bus: u8
}


#[derive(Asset, TypePath)]
struct GibbyAudio {
    /// Sample rate of the MasterDecoder, by default set to 441000.
    sample_rate : u32,
    /// Used to tell audio processors to send new audio buffers.
    senders: Vec<Option<Sender<bool>>>,
    /// Used to recieve audio buffers from audio processors.
    recievers: Vec<Option<Receiver<[f32; BUFFER_SIZE]>>>,
}
impl GibbyAudio {
    /// Establish connection between audio processors and MasterDecoder through 'crossbeam' channels.
    pub fn set_audio_channels(&mut self, sender: Sender<bool>, reciever: Receiver<[f32; BUFFER_SIZE]>, index: usize){
        if sender.len() <= index {
            self.senders.resize(index+1, None);
            self.recievers.resize(index+1, None);
        }
        self.senders[index] = Some(sender);
        self.recievers[index] = Some(reciever);
    }
}

// This decoder is responsible for playing the audio,
// and so stores data about the audio being played.
struct MasterDecoder {
    current_progress: f64,
    current_channel: i32,
    progress_per_frame: f64,
    sample_rate: u32,
    senders: Vec<Option<Sender<bool>>>,
    recievers: Vec<Option<Receiver<[f32; BUFFER_SIZE]>>>,
    in_buffers: Vec<[f32; BUFFER_SIZE]>,
    out_buffers: Vec<[f32; BUFFER_SIZE]>
}

impl MasterDecoder {
    fn new( 
        sample_rate : u32, 
        senders: Vec<Option<Sender<bool>>>,
        recievers: Vec<Option<Receiver<[f32; BUFFER_SIZE]>>>
    ) -> Self {
        MasterDecoder {
            current_progress: 0.0,
            current_channel: 1,
            progress_per_frame: 1.0,
            sample_rate: sample_rate,
            senders: senders.clone(),
            recievers: recievers.clone(),
            in_buffers: vec![[0.0; BUFFER_SIZE]; AUDIO_PROCESSOR_THREAD_COUNT],
            out_buffers: vec![[0.0; BUFFER_SIZE]; AUDIO_PROCESSOR_THREAD_COUNT]
        }
    }
}

// `Source` is what allows the audio source to be played by bevy.
// This trait provides information on the audio.
impl Source for MasterDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(8).unwrap()
    }

    fn sample_rate(&self) -> SampleRate  {
        SampleRate::new(self.sample_rate).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

// The decoder must implement iterator so that it can implement `Decodable`.
impl Iterator for MasterDecoder {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {

        // Put new buffers in in_buffers
        for x in 0..self.recievers.len() {
            match &self.recievers[x] {
                Some(val) => 
                for msg in val.try_iter() {
                    self.in_buffers[x] = msg;
                },
                None => (),
            }
        }

        self.current_channel += 1;
        if self.current_channel > 7{
            self.current_channel = 0;
        }

        let buffer_size = BUFFER_SIZE;
        let index = self.current_progress as usize;
        let sample: usize;
        let mut result: f32 = 0.0;

        if index < self.current_channel as usize {
            self.current_channel = index as i32;
        }

        sample = index;

        self.current_progress += self.progress_per_frame;

        if self.current_progress < buffer_size as f64 {

            // Set result to outbuffer contents.
            result = 0.0;
            for out_buffer in &self.out_buffers {
                result += out_buffer[sample];
            }

        }
        else{

            let mut inital_audio_buffer_request = false;
            for x in 0..self.in_buffers.len() {
                if self.in_buffers[x] == [-99999.0; BUFFER_SIZE] {
                    inital_audio_buffer_request = true;
                }
            }

            if inital_audio_buffer_request == false {

                for x in 0..self.senders.len() {

                    // Set result to outbuffer contents one last time.
                    // Then we put in_buffers into out_buffers.
                    // Set in_buffers to be -99999.0, which basically means empty.
                    result = 0.0;
                    result += self.out_buffers[x][sample];
                    self.out_buffers[x] = self.in_buffers[x];
                    self.in_buffers[x] = [-99999.0; BUFFER_SIZE];

                    // Tell audio processors to create more audio buffers.
                    if let Some(val) = &self.senders[x]{
                        let _ = val.send(true);
                    }
                }
                self.current_channel += 10;
                self.current_progress = 0.0;
            }
            else
            {
                // Tell audio processors to create more audio buffers.
                // Initally, we don't have anything in the in_buffers to put in the out_buffers.
                for x in 0..self.senders.len() {
                    if let Some(val) = &self.senders[x]{
                        let _ = val.send(true);
                    }
                }
                self.current_channel = 10;
                self.current_progress = 0.0;
            }
        }

        Some(result)

    }
}

// Finally `Decodable` can be implemented for our `DecodableAudio`.
impl Decodable for GibbyAudio {
    type Decoder = MasterDecoder;
    //type DecoderItem =  <MasterDecoder as Iterator>::Item;

    fn decoder(&self) -> Self::Decoder {
        MasterDecoder::new(
            self.sample_rate,
            self.senders.clone(),
            self.recievers.clone()
        )
    }
}

/// A plugin for running the Gibby Audio Engine. 
pub struct GibbyAudioPlugin;

impl Plugin for GibbyAudioPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<GibbyAudio>();
        app.init_resource::<AudioSamples>();
        app.init_resource::<AudioProcessorData>();
        app.init_resource::<GibbyAudioResources>();
        app.init_resource::<AudioEmitterEntityID>();
        app.add_systems(Startup, setup);

        app.add_systems(Update, connect_audio_resources_and_emitters);
        app.add_systems(Update, connect_busses_to_processors);
        app.add_systems(Update, update_audio_listener_position);
        app.add_systems(Update, (
            process_audio_updates,
            process_audio_positions,
            process_audio_feedback,
            process_reverb_zones,
            reset_audio_resources
        ).chain());

        app.add_observer(removed_audio_emitter);
        app.add_observer(removed_audio_bus);

        app.add_systems(Update, begin_audio_processing);

    }
}


/// Tell audio processors when AudioEmitters and AudiBusses have been updated.
fn process_audio_updates (
    ga_resources: ResMut<GibbyAudioResources>,
    mut audio_emitter_query: Query<&mut AudioEmitter>,
    mut audio_bus_query: Query<&mut AudioBus>
){
    for mut emitter in audio_emitter_query.iter_mut() {
        if ga_resources.emitter_update_senders.len() > emitter.audio_processor as usize{
            if emitter.update {
                let _ = ga_resources.emitter_update_senders[emitter.audio_processor as usize].send(emitter.info.clone());
                emitter.info.effects_vec_change = false;
                emitter.info.play_position_change = false;
                emitter.update = false;
            }

        }
        
    }
    for mut bus in audio_bus_query.iter_mut() {
        if ga_resources.bus_update_senders.len() > bus.audio_processor as usize{
            if bus.update {
                let _ = ga_resources.bus_update_senders[bus.audio_processor as usize].send(bus.info.clone());
                bus.info.effects_vec_change = false;
                bus.update = false;
            }
        }
        
    }
}

/// Tell audio processors when AudioEmitters positions have updated.
fn process_audio_positions (
    ga_resources: ResMut<GibbyAudioResources>,
    audio_emitter_transform_query: Query<(&GlobalTransform, &AudioEmitter), Changed<GlobalTransform>>,
){
    for emitter_transform in audio_emitter_transform_query.iter() {
        if ga_resources.emitter_position_senders.len() > emitter_transform.1.audio_processor as usize{
            let _ = ga_resources.emitter_position_senders[emitter_transform.1.audio_processor as usize].send(
                (emitter_transform.1.info.id, emitter_transform.0.translation()));
        }
        
    }
}

/// Return data from audio processors back to AudioEmitters.
/// Specifically: 'is_playing' and 'play_position' since these are the only
/// properties written to by the audio processors.
fn process_audio_feedback (
    ga_resources: ResMut<GibbyAudioResources>,
    mut audio_emitter_feedback_query: Query<&mut AudioEmitter>,
    entities: ResMut<AudioEmitterEntityID>,
){

    // Feed back on if still playing
    for audio_processor in 0..ga_resources.audio_processor_count {
        if ga_resources.emitter_feedback_receivers.len() > audio_processor as usize{
            for msg in ga_resources.emitter_feedback_receivers[audio_processor as usize].try_iter() {
                if let Some(entity_key) = entities.entities.get(&(msg.0, 0 as u8)){
                    if let Ok(mut emitter) = audio_emitter_feedback_query.get_mut(*entity_key) {
                        emitter.info.is_playing = msg.1.0;
                        emitter.info.play_position = msg.1.1;
                    }
                }
            }
        }
    }
}


/// Check if the reset state has been changed so we can reset the audio engine.
fn reset_audio_resources (
    mut ga_resources: ResMut<GibbyAudioResources>,
    mut audio_emitter_query: Query<(&mut AudioEmitter, Entity)>,
    audio_bus_query: Query<(&AudioBus, Entity)>,
    mut processor_data: ResMut<AudioProcessorData>,
    mut entities: ResMut<AudioEmitterEntityID>,
    mut commands: Commands, 
){
    
    if ga_resources.reset_audio_processors != ResetAudioState::NoReset {
        let effects_vec: Vec<AudioEffect> = Default::default();
        
        // Despawn old buses
        if ga_resources.reset_audio_processors == ResetAudioState::ResetFull {
            for (bus, entity) in audio_bus_query.iter() {
                if bus.info.id != 0 {
                    commands.entity(entity).despawn();
                } 
                else {
                    let info = AudioBusInfo {
                        id: 0 as u8,
                        send_id: 0,
                        volume: 1.0,
                        hierarchy_level: 0,
                        output: AudioBusOutputType::LR,
                        effects_vec_change: false,
                        effects: effects_vec.clone(),
                    };
                    let _ = ga_resources.bus_update_senders[bus.audio_processor as usize].send(info);
                }
            }
        }

        // Reorder Emitters
        if ga_resources.reset_audio_processors == ResetAudioState::PartialResetAndRestore {
            // Reorder existsing emitters inside audio_emitter_query

            let mut existing_emitters: Vec<u64> = vec![];
            let mut new_emitters: Vec<u64> = vec![];
            let emitters_count: usize; // = 0;
            let mut smallest: u64 = 0;
            let mut smallest_index: usize = 0;
            let mut reordered_id: usize = 0;
            for (emitter, _entity) in audio_emitter_query.iter_mut() {
                existing_emitters.push(emitter.info.id);
                new_emitters.push(emitter.info.id);
            }
            emitters_count = existing_emitters.len();
            for _x in 0..emitters_count {
                for y in 0..existing_emitters.len() {
                    if existing_emitters[y] < smallest {
                        smallest = existing_emitters[y];
                        smallest_index = y;
                    }
                }
                for y in 0..new_emitters.len() {
                    if new_emitters[y] < reordered_id as u64{
                        new_emitters[y] -= smallest;
                    }
                }
                existing_emitters[smallest_index] += reordered_id as u64;
                reordered_id += 1;
                existing_emitters.remove(smallest_index);
            }
            for (index, (mut emitter, entity)) in audio_emitter_query.iter_mut().enumerate() {

                entities.ids.remove(&(entity));
                entities.entities.remove(&(emitter.info.id, emitter.audio_processor));

                // Set Reordered IDs
                emitter.info.id = new_emitters[index];

                // Set entities
                entities.ids.insert(entity, (emitter.info.id, emitter.audio_processor));
                entities.entities.insert((emitter.info.id, emitter.audio_processor), entity);
            }

            ga_resources.next_audio_emitter_id = emitters_count as u64;

            // clear existing audio processor emitters, will get added as new emitters
            for audio_processor in 0..ga_resources.audio_processor_count {
                processor_data.audio_processor_emitters[audio_processor as usize].clear();
            }
        }

        // Disconnect emitters, but they will later be reconnected and these vectors will be refilled
        if ga_resources.reset_audio_processors == ResetAudioState::ResetFull 
        || ga_resources.reset_audio_processors == ResetAudioState::ResetAndRestore {
            processor_data.audio_processor_count = 0;
            processor_data.audio_processor_emitters.clear();
            entities.ids.clear();
            entities.entities.clear();
        }

        // Completely clear all audio resources
        if ga_resources.reset_audio_processors == ResetAudioState::ResetFull {
            processor_data.audio_processor_samples.clear();
            ga_resources.audio_samples.clear();
            ga_resources.audio_decoders.clear();
            ga_resources.audio_decoder_names.clear();
        }

        // We remove only the unused resources.
        if ga_resources.reset_audio_processors == ResetAudioState::PartialResetAndRestore {
            let mut emitter_info_vec : Vec<AudioEmitterInfo> = Default::default();
            for (emitter, _entity) in audio_emitter_query.iter() {
                emitter_info_vec.push(emitter.info.clone());
            }
            gather_unused_audio_resources (&mut ga_resources, emitter_info_vec, true);
            
            ga_resources.audio_decoders.clear();
            ga_resources.audio_decoder_names.clear();

            ga_resources.update_emitter_audio_resources = true;
            for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
                emitter.info.res_id = None;
            }
        }

        // Tell Audio processors how to handle resetting
        for sender in ga_resources.reset_senders.iter() {
            if ga_resources.reset_audio_processors == ResetAudioState::PartialResetAndRestore {
                let _ = sender.send(AudioProcessorClear::UnusedResources);
            }
            else {
                let _ = sender.send(AudioProcessorClear::Everything);
                processor_data.audio_processor_count += 1;
                processor_data.audio_processor_emitters.push(Vec::new());
                if ga_resources.reset_audio_processors == ResetAudioState::ResetFull {
                    processor_data.audio_processor_samples.push(Vec::new());
                }
            }
        }

        if ga_resources.reset_audio_processors == ResetAudioState::ResetAndRestore ||
        ga_resources.reset_audio_processors == ResetAudioState::PartialResetAndRestore {
            // Restore Decoders
            for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
                if emitter.info.realtime_decoding {
                    ga_resources.update_emitter_audio_resources = true;
                    emitter.info.res_id = None;
                    emitter.info.res_name = new_audio_decoder(
                        &mut ga_resources,
                        emitter.info.file_name.clone(),
                        emitter.info.file_ext.clone());
                }
            }

            // Restore Samples
            for (index, samples) in processor_data.audio_processor_samples.iter().enumerate() {
                if index == 0 {
                    for sample_index in samples.iter() {
                        let _ = ga_resources.new_audio_asset_senders[index].send((
                            *sample_index as u64,
                            ga_resources.audio_samples[*sample_index].data.clone(), 
                            ga_resources.audio_samples[*sample_index].channels, 
                            ga_resources.audio_samples[*sample_index].rate));
                    }
                }
            }
        }

        // Remove all AudioEmitter componenets. We don't despawn them though.
        if ga_resources.reset_audio_processors == ResetAudioState::ResetFull {
            for (_emitter, entity) in audio_emitter_query.iter() {
                commands.entity(entity).remove::<AudioEmitter>();
            }
            ga_resources.next_audio_emitter_id = 0;
        }

        // Revert back to the default state
        ga_resources.reset_audio_processors = ResetAudioState::NoReset;
    }
}

/// Find the nearest Reverb Zone to an AudioEmitter to apply reverb.
fn process_reverb_zones (
    audio_zone_query: Query<(&ReverbZone, &GlobalTransform)>,
    mut audio_emitter_query: Query<(&mut AudioEmitter, &GlobalTransform)>
) {
    let mut smallest_zone_distance = 99999.9;
    let mut current_non_reverb_send = 0.0;
    let mut current_reverb_send = 0.0;
    let mut current_non_reverb_index = 0;
    let mut current_reverb_index = 0;

    for (mut emitter, emitter_transform) in audio_emitter_query.iter_mut() {
        for (zone, zone_transform) in audio_zone_query.iter() {
            let distance = (*emitter_transform).translation().distance((*zone_transform).translation());
            let mut reverb_percent = 0.0;
            let mut non_reverb_percent = 0.0;
            if distance > (*zone).outer_radius {
                non_reverb_percent = 1.0;
            }
            else if distance < (*zone).inner_radius {
                reverb_percent = 1.0;
            }
            else {
                non_reverb_percent = (distance - (*zone).inner_radius) / ((*zone).outer_radius - (*zone).inner_radius);
                reverb_percent = 1.0 - non_reverb_percent;
                emitter.update = true;
            }
            if distance - (*zone).outer_radius < smallest_zone_distance {
                smallest_zone_distance = distance - (*zone).outer_radius;
                current_non_reverb_send = non_reverb_percent;
                current_reverb_send = reverb_percent;
                current_non_reverb_index = (*zone).non_reverb_bus;
                current_reverb_index = (*zone).reverb_bus;
            }
        }
        let mut send_levels = emitter.info.send_levels.clone();
        send_levels.resize(((current_reverb_index + 1) as usize).max(
            (current_non_reverb_index + 1) as usize).max(emitter.info.send_levels.len()), 0.0);
        send_levels[current_non_reverb_index  as usize] = current_non_reverb_send;
        send_levels[current_reverb_index  as usize] = current_reverb_send;
        emitter.info.send_levels = send_levels;
    }
}

/// Connects audio processors to MasterDecoder and connects AudioEmitters to audio processors.
fn begin_audio_processing(
    mut gibby_assets : ResMut<Assets<GibbyAudio>>,
    mut ga_resources: ResMut<GibbyAudioResources>,
    mut entities: ResMut<AudioEmitterEntityID>,
    mut processor_data: ResMut<AudioProcessorData>,
    mut audio_emitter_query: Query<(&AudioEmitter, Entity, &Transform)>,
) {

    for (emitter, entity, transform) in audio_emitter_query.iter_mut() {

        // If emitter is not in audio_processor_emitters, we add it
        let mut new_emitter = true;
        for t in 0..processor_data.audio_processor_count{
            for t2 in processor_data.audio_processor_emitters.iter().enumerate(){
                if t as usize == t2.0 {
                    if t2.1.contains(&(emitter.info.id))
                    {
                        new_emitter = false;
                        break;
                    }
                }
            }
        }
        if new_emitter == false{
            continue;
        }


        // Connect Audio Processors to Master Decoder if not connected
        for gibby_asset in gibby_assets.iter_mut(){
            if ga_resources.start_senders.len() == 4 && ga_resources.completion_receivers.len() == 4 {
                if ga_resources.audio_processor_connected_check[emitter.audio_processor as usize] == false {
                    gibby_asset.1.set_audio_channels(
                        ga_resources.start_senders[emitter.audio_processor as usize].clone(), 
                        ga_resources.completion_receivers[emitter.audio_processor as usize].clone(),
                        emitter.audio_processor as usize);
                    ga_resources.audio_processor_connected_check[emitter.audio_processor as usize] = true;
                }
            }
        }

        entities.ids.insert(entity, (emitter.info.id, emitter.audio_processor));
        entities.entities.insert((emitter.info.id, emitter.audio_processor), entity);

        if ga_resources.emitter_add_senders.len() > 0{

            // Incase we sent our audio samples to another audio processor, make sure emitter.audio_processor has them too.
            // If it already has the samples, nothing happens.
            if emitter.info.realtime_decoding == false {
                ga_resources.new_audio_samples_queue.push((emitter.audio_processor as usize, emitter.info.file_name.clone(), emitter.info.file_ext.clone()));
            }

            let _ = ga_resources.emitter_add_senders[emitter.audio_processor as usize].send(emitter.info.clone());
            let _ = ga_resources.emitter_position_senders[emitter.audio_processor as usize].send((emitter.info.id, transform.translation));
        }

        // Add the new emitter to audio_processor_emitters so we know it has already been added
        if processor_data.audio_processor_emitters.len() > emitter.audio_processor as usize {
            if DEBUG_NEW_RESOURCES {
                println!("Connect Emitter: {:?} to Audio Processor: {:?}", emitter.info.id, emitter.audio_processor);
            }
            processor_data.audio_processor_emitters[emitter.audio_processor as usize].push(emitter.info.id);
            ga_resources.update_emitter_audio_resources = true;
        }

    }
}

/// Tell audio processors when the listener's position has updated.
/// We currently use 'CameraController' as the the listener and assume there is only one.
fn update_audio_listener_position(
    camera_query : Query<&GlobalTransform, With<CameraController>>,
    mut ga_resources: ResMut<GibbyAudioResources>,    
) {
    if let Ok(cam_transform) = camera_query.single() {
        for sender in ga_resources.listener_position_senders.iter_mut(){
            let _ = sender.send((
                cam_transform.translation(),
                cam_transform.right().as_vec3(),
                cam_transform.forward().as_vec3(),
                cam_transform.up().as_vec3()));
        }
    }
}

/// On the removal / despawning of an entity with AudioEmitter, notify its 
/// audio processor and remove the AudioEmitter from the AudioEmitterEntityID resource.
fn removed_audio_emitter(
    removed_emitter: On<Remove<AudioEmitter>>,
    //remove: On<Remove, AudioEmitter>, 
    mut entities: ResMut<AudioEmitterEntityID>,
    ga_resources: ResMut<GibbyAudioResources>,    
) {
    let mut removed_id: (u64, u8) = (0,0);
    if let Some(id) = entities.ids.get(&(removed_emitter.entity)) {
        removed_id = *id;
        if ga_resources.emitter_remove_senders.len() > 0{
            let _ = ga_resources.emitter_remove_senders[id.1 as usize].send(id.0);
        }
    }
    entities.entities.remove(&removed_id);
    entities.ids.remove(&(removed_emitter.entity));
}

/// On the removal / despawning of an entity with AudioBus, notify its audio processor.
fn removed_audio_bus(
    removed_bus: On<Remove<AudioBus>>,
    bus_query: Query<&AudioBus>,
    ga_resources: ResMut<GibbyAudioResources>,    
) {
    if let Ok(bus) = bus_query.get(removed_bus.entity) {
        if ga_resources.bus_remove_senders.len() > bus.audio_processor as usize {
            let _ = ga_resources.bus_remove_senders[bus.audio_processor as usize].send(bus.info.id);
        }
    }
}

/// Create the GibbyAudio asset / MasterDecoder and initiallize GibbyAudioResources fields.
fn setup(
    mut gibby_assets : ResMut<Assets<GibbyAudio>>, 
    mut ga_resources: ResMut<GibbyAudioResources>,
    mut processor_data: ResMut<AudioProcessorData>,
    mut commands: Commands
){
    // add a `GibbyAudio` to the asset server so that it can be played
    let gibby_audio_handle = gibby_assets.add(GibbyAudio {
        sample_rate: 44100,
        senders: Default::default(),
        recievers: Default::default(),
    });
    commands.spawn(AudioPlayer(gibby_audio_handle));

    let mut emitter_add_senders: Vec<Sender<AudioEmitterInfo>> = Default::default();
    let mut emitter_remove_senders: Vec<Sender<u64>> = Default::default();
    let mut emitter_update_senders: Vec<Sender<AudioEmitterInfo>> = Default::default();
    let mut emitter_position_senders: Vec<Sender<(u64, Vec3)>> = Default::default();
    let mut listener_position_senders: Vec<Sender<(Vec3, Vec3, Vec3, Vec3)>> = Default::default();
    let mut bus_add_senders: Vec<Sender<AudioBusInfo>> = Default::default();
    let mut bus_remove_senders: Vec<Sender<u8>> = Default::default();
    let mut bus_update_senders: Vec<Sender<AudioBusInfo>> = Default::default();
    let mut new_audio_asset_senders: Vec<Sender<(u64, Vec<f32>, u8, u32)>> = Default::default();
    let mut new_audio_decoder_senders: Vec<Sender<(u64, Option<AudioDecoder>)>> = Default::default();
    let mut start_senders: Vec<Sender<bool>> = Default::default();
    let mut completion_receivers: Vec<Receiver<[f32; BUFFER_SIZE]>> = Default::default();
    let mut reset_senders: Vec<Sender<AudioProcessorClear>> = Default::default();
    let mut emitter_feedback_receivers: Vec<Receiver<(u64, (bool, f32))>> = Default::default();

    //let task_pool = AsyncComputeTaskPool::get();

    for current_audio_processor in 0..AUDIO_PROCESSOR_THREAD_COUNT {
        let (start_sender, start_receiver) = crossbeam_channel::bounded(1);
        let (mixer_sender, mixer_receiver) = crossbeam_channel::bounded(1);
        let (reset_sender, reset_receiver) = crossbeam_channel::bounded(1);

        let (new_audio_asset_sender, new_audio_asset_receiver) = crossbeam_channel::unbounded();
        let (new_audio_decoder_sender, new_audio_decoder_receiver) = crossbeam_channel::unbounded();

        let (emitter_add_sender, emitter_add_receiver) = crossbeam_channel::unbounded();
        let (emitter_remove_sender, emitter_remove_receiver) = crossbeam_channel::unbounded();
        let (emitter_update_sender, emitter_update_receiver) = crossbeam_channel::unbounded();
        let (emitter_position_sender, emitter_position_receiver) = crossbeam_channel::unbounded();
        let (listener_position_sender, listener_position_reciever) = crossbeam_channel::unbounded();
        let (emitter_feedback_sender, emitter_feedback_receiver) = crossbeam_channel::unbounded();
        let (bus_add_sender, bus_add_receiver) = crossbeam_channel::unbounded();
        let (bus_remove_sender, bus_remove_receiver) = crossbeam_channel::unbounded();
        let (bus_update_sender, bus_update_receiver) = crossbeam_channel::unbounded();

        emitter_add_senders.push(emitter_add_sender);
        emitter_remove_senders.push(emitter_remove_sender);
        emitter_update_senders.push(emitter_update_sender);
        emitter_position_senders.push(emitter_position_sender);
        listener_position_senders.push(listener_position_sender);
        bus_add_senders.push(bus_add_sender);
        bus_remove_senders.push(bus_remove_sender);
        bus_update_senders.push(bus_update_sender);
        new_audio_asset_senders.push(new_audio_asset_sender);
        new_audio_decoder_senders.push(new_audio_decoder_sender);
        start_senders.push(start_sender);
        completion_receivers.push(mixer_receiver);
        reset_senders.push(reset_sender);
        emitter_feedback_receivers.push(emitter_feedback_receiver);

        let effects_vec: Vec<AudioEffect> = Default::default();
        
        // Examples of effects we could put on the 0th bus / master bus:
        //effects_vec.push(AudioEffect::PitchShifter { semitones: 2.0 });
        //effects_vec.push(AudioEffect::Amplifier { multiplier: 5.0 });
        //effects_vec.push(AudioEffect::Reverb { fade: 0.9, comb_filter_feedback: 0.85, all_pass_feedback: 0.5, wet: 1.0, dry: 0.25 });
        //effects_vec.push(AudioEffect::Chorus { delay: 32768, input_volume: 0.3, voice_count: 3, oscillation_speed: 0.000001 });
        //effects_vec.push(AudioEffect::Compressor { compression_level: 1.0, compression_cap: 0.95 });
        //effects_vec.push(AudioEffect::Delay { delay: 32768, input_volume: 0.5, voice_count: 3 });
        //effects_vec.push(AudioEffect::Distortion { multiplier: 10.0, distortion_cap: 0.5 });
        //effects_vec.push(AudioEffect::Widen { multiplier: 1.0 });
        //effects_vec.push(AudioEffect::Amplifier { multiplier: 2.0 });
        //effects_vec.push(AudioEffect::Randomize { multiplier: 0.001 });
        //effects_vec.push(AudioEffect::Rounding { decimal_rounding: 2.0 });
        //effects_vec.push(AudioEffect::LowPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::HighPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::AllPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::BandPass { center_frequency: 500.0, band_width: 1.0 });
        //effects_vec.push(AudioEffect::Notch { center_frequency: 500.0, band_width: 1.0 });
        //effects_vec.push(AudioEffect::LowShelf { shelving_mid_frequency: 500.0, slope: 1.0, db_gain: 3.0 });
        //effects_vec.push(AudioEffect::HighShelf { shelving_mid_frequency: 500.0, slope: 1.0, db_gain: 3.0 });
        //effects_vec.push(AudioEffect::PeakingEQ { center_frequency: 500.0, band_width: 1.0, db_gain: 3.0 });

        let info = AudioBusInfo {
            id: 0 as u8,
            send_id: 0,
            volume: 1.0,
            hierarchy_level: 0,
            output: AudioBusOutputType::LR,
            effects_vec_change: false,
            effects: effects_vec.clone(),
        };
        commands.spawn(AudioBus {
            audio_processor: current_audio_processor as u8,
            info: info.clone(),
            update: false
        });
        let _ = bus_add_senders[current_audio_processor].send(info.clone());

        //let audio_processor_task = task_pool.spawn(async move {
        //task_pool.spawn(async move {
        let _handle = thread::spawn( move || {
            gibby_audio_processor::async_audio_processor(
                mixer_sender.clone(),
                emitter_feedback_sender.clone(),
                reset_receiver.clone(),
                start_receiver.clone(),
                emitter_update_receiver.clone(),
                emitter_add_receiver.clone(),
                emitter_remove_receiver.clone(),
                bus_update_receiver.clone(),
                bus_add_receiver.clone(),
                bus_remove_receiver.clone(),
                emitter_position_receiver.clone(),
                listener_position_reciever.clone(),
                new_audio_asset_receiver.clone(),
                new_audio_decoder_receiver.clone(),
            )//.await
        });//.detach();
        
        processor_data.audio_processor_count += 1;//audio_processor_task);
        processor_data.audio_processor_emitters.push(Vec::new());
        processor_data.audio_processor_samples.push(Vec::new());
        
    }

    ga_resources.emitter_add_senders = emitter_add_senders;
    ga_resources.emitter_remove_senders = emitter_remove_senders;
    ga_resources.emitter_update_senders = emitter_update_senders;
    ga_resources.emitter_position_senders = emitter_position_senders;
    ga_resources.listener_position_senders = listener_position_senders;
    ga_resources.bus_add_senders = bus_add_senders;
    ga_resources.bus_remove_senders = bus_remove_senders;
    ga_resources.bus_update_senders = bus_update_senders;
    ga_resources.new_audio_asset_senders = new_audio_asset_senders;
    ga_resources.new_audio_decoder_senders = new_audio_decoder_senders;
    ga_resources.start_senders = start_senders;
    ga_resources.completion_receivers = completion_receivers;
    ga_resources.reset_senders = reset_senders;
    ga_resources.emitter_feedback_receivers = emitter_feedback_receivers;
    ga_resources.audio_processor_count = 4;

}

/// Add AudioSamples to GibbyAudioResources
fn register_audio_resource (mut ga_resources: ResMut<GibbyAudioResources>, file_name : String, file_extension : String) -> ResMut<GibbyAudioResources>{
    let (samples, channels, rate): (Vec<f32>, u8, u32) = read_file_for_samples(file_name.clone(), file_extension.clone());
    ga_resources.audio_samples.push(AudioSamples{data: samples.clone(), channels, rate, name: file_name});
    ga_resources.update_emitter_audio_resources = true;
    ga_resources
}

/// Add AudioDecoder to GibbyAudioResources
fn register_audio_decoder (mut ga_resources: ResMut<GibbyAudioResources>, file_name : String, file_extension : String) -> ResMut<GibbyAudioResources>{
    let trimmed_file_name: Vec<&str> = file_name.split("_id_").collect();
    let (decoder, format, channels, rate, track, total_samples): 
    (Box<dyn Decoder>, Box<dyn FormatReader>, u8, u32, u32, u32) = read_file_for_decoder(trimmed_file_name[0].to_string(), file_extension.clone(), true);
    ga_resources.audio_decoders.push(Some(AudioDecoder
        {decoder: decoder, format: format, channels, rate, track, sample_count: total_samples}));
    ga_resources.audio_decoder_names.push(file_name);
    ga_resources.update_emitter_audio_resources = true;
    ga_resources
}

/// Define a new AudioDecoder and queue it up for being added to GibbyAudioResources and to an audio processor.
pub fn new_audio_decoder (
    ga_resources: &mut ResMut<GibbyAudioResources>, 
    file_name : String, 
    file_extension : String,
) -> String {

    let mut new_name : String = file_name.clone();
    // format!("{:08}", 42); // "00000042"
    let concatenated = vec! [
        new_name.clone(),
        "_id_".to_string(), 
        format!("{:08}", ga_resources.audio_decoders.len() + ga_resources.new_audio_decoders_queue.len())
        ];
    new_name = concatenated.concat();
    ga_resources.new_audio_decoders_queue.push((new_name.clone(), file_extension.clone()));
    ga_resources.update_emitter_audio_resources = true;

    new_name.clone()
}

/// Define new audio samples and queue it up for being added to GibbyAudioResources and to audio processors.
pub fn new_audio_samples (
    ga_resources: &mut ResMut<GibbyAudioResources>, 
    file_name : String, 
    file_extension : String,
) {
    let new_name : String = file_name.clone();
    // The first parameter represents the audio processor and there is likely not 9999 audio processors
    // meaning that by default no audio processors will get a copy of these samples.
    ga_resources.new_audio_samples_queue.push((9999, new_name.clone(), file_extension.clone()));
    ga_resources.update_emitter_audio_resources = true;
}

/// Build new AudioEmitterInfo to be used in an AudioEmitter.
pub fn new_audio_emitter_info (
    ga_resources: &mut ResMut<GibbyAudioResources>,
    audio_processor : usize,
    file_name : String, 
    file_extension : String,
    start_time : f32,
    play_on_start : bool,
    loopable : bool,
    realtime_decoding : bool
) -> AudioEmitterInfo{

    let mut path: String = "assets/".to_string();
    path.push_str(&file_name);
    let extension_with_period = ".".to_string() + &file_extension;
    path.push_str(&extension_with_period);

    let mut valid_file = false;
    if let Ok(_src) = std::fs::File::open(path) {
        valid_file = true;
    }

    if valid_file == true {
        let mut new_name : String = file_name.clone();
        if realtime_decoding {
            // format!("{:08}", 42); // "00000042"
            let concatenated = vec! [
                file_name.clone(),
                "_id_".to_string(), 
                format!("{:08}", ga_resources.audio_decoders.len() + ga_resources.new_audio_decoders_queue.len())
                ];
            new_name = concatenated.concat();
            ga_resources.new_audio_decoders_queue.push((new_name.clone(), file_extension.clone()));
        }
        else {
            ga_resources.new_audio_samples_queue.push((audio_processor, new_name.clone(), file_extension.clone()));
        }

        let effects_vec: Vec<AudioEffect> = Default::default();

        // Examples of effects you could put on this emitter:
        //effects_vec.push(AudioEffect::PitchShifter { semitones: 2.0 });
        //effects_vec.push(AudioEffect::Reverb { fade: 0.9, comb_filter_feedback: 0.85, all_pass_feedback: 0.5, wet: 1.0, dry: 0.25 });
        //effects_vec.push(AudioEffect::Chorus { delay: 32768, input_volume: 0.3, voice_count: 3, oscillation_speed: 0.000001 });
        //effects_vec.push(AudioEffect::Compressor { compression_level: 1.0, compression_cap: 0.95 });
        //effects_vec.push(AudioEffect::Delay { delay: 32768, input_volume: 0.5, voice_count: 3 });
        //effects_vec.push(AudioEffect::Distortion { multiplier: 10.0, distortion_cap: 0.5 });
        //effects_vec.push(AudioEffect::Widen { multiplier: 1.0 });
        //effects_vec.push(AudioEffect::Amplifier { multiplier: 2.0 });
        //effects_vec.push(AudioEffect::Randomize { multiplier: 0.001 });
        //effects_vec.push(AudioEffect::Rounding { decimal_rounding: 2.0 });
        //effects_vec.push(AudioEffect::LowPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::HighPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::AllPass { frequency_cutoff: 500.0, q_factor: 0.707 });
        //effects_vec.push(AudioEffect::BandPass { center_frequency: 500.0, band_width: 1.0 });
        //effects_vec.push(AudioEffect::Notch { center_frequency: 500.0, band_width: 1.0 });
        //effects_vec.push(AudioEffect::LowShelf { shelving_mid_frequency: 500.0, slope: 1.0, db_gain: 3.0 });
        //effects_vec.push(AudioEffect::HighShelf { shelving_mid_frequency: 500.0, slope: 1.0, db_gain: 3.0 });
        //effects_vec.push(AudioEffect::PeakingEQ { center_frequency: 500.0, band_width: 1.0, db_gain: 3.0 });

        if DEBUG_NEW_RESOURCES {
            println!("New Emitter Info: {:?} > {:?}", new_name.clone(), ga_resources.next_audio_emitter_id);
        }
        let info = AudioEmitterInfo{
            id: ga_resources.next_audio_emitter_id,
            res_id: None,
            res_name: new_name.clone(),
            file_name: file_name.clone(),
            file_ext: file_extension.clone(),
            realtime_decoding: realtime_decoding,
            hrtf: true,
            is_playing: play_on_start,
            loopable: loopable,
            volume: 1.0,
            priority: 128,
            effects_vec_change: false,
            play_position_change: false,
            loop_position: 0.0,
            play_position: start_time,
            end_position: 0.0,
            progress_per_frame: 1.0,
            spatial_panning: 1.0,
            stereo_panning: 0.0,
            surround_panning: [1.0; 8],
            doppler: 1.0,
            attenuation: AttenuationType::Logarithmic,
            attenuation_max: 50.0,
            attenuation_min: 5.0,
            high_frequncy_attenuation: 5000.0,
            send_levels: vec![1.0, 0.0],
            process_stereo: true,
            process_stereo_distance: 12.0,
            effects: effects_vec,
            sample_interpolation: SampleInterpolation::Lerp
        };

        ga_resources.next_audio_emitter_id += 1;
        ga_resources.update_emitter_audio_resources = true;
        info
    } 
    else {
        new_audio_emitter_info_no_resources (ga_resources, realtime_decoding)
    }
}

/// Build a default new AudioEmitterInfo that has no audio resources attached to it.
pub fn new_audio_emitter_info_no_resources (
    ga_resources: &mut ResMut<GibbyAudioResources>, 
    realtime_decoding : bool
) -> AudioEmitterInfo {

    let effects_vec: Vec<AudioEffect> = Default::default();

    if DEBUG_NEW_RESOURCES {
        println!("New Emitter Info: \"\" > {:?}", ga_resources.next_audio_emitter_id);
    }

    let info = AudioEmitterInfo{
        id: ga_resources.next_audio_emitter_id,
        res_id: None,
        res_name: "".to_string(),
        file_name: "".to_string(),
        file_ext: "".to_string(),
        hrtf: false,
        realtime_decoding: realtime_decoding,
        is_playing: false,
        loopable: false,
        volume: 1.0,
        priority: 128,
        effects_vec_change: false,
        play_position_change: false,
        loop_position: 0.0,
        play_position: 0.0,
        end_position: 0.0,
        progress_per_frame: 1.0,
        spatial_panning: 1.0,
        stereo_panning: 0.0,
        surround_panning: [1.0; 8],
        doppler: 1.0,
        attenuation: AttenuationType::Logarithmic,
        attenuation_max: 50.0,
        attenuation_min: 5.0,
        high_frequncy_attenuation: 5000.0,
        send_levels: vec![1.0],
        process_stereo: true,
        process_stereo_distance: 25.0,
        effects: effects_vec,
        sample_interpolation: SampleInterpolation::Lerp
    };

    ga_resources.next_audio_emitter_id += 1;
    //ga_resources.update_emitter_audio_resources = true;
    info
}

/// Spawns a new AudioEmitter. Returns an Entity id.
pub fn new_audio_emitter (
    ga_resources: &mut ResMut<GibbyAudioResources>,
    commands : &mut Commands,
    audio_processor : usize,
    file_name : String, 
    file_extension : String,
    start_time : f32,
    play_on_start : bool,
    loopable : bool,
    realtime_decoding : bool
) -> Entity {
    
    let info: AudioEmitterInfo;

    let mut path: String = "assets/".to_string();
    path.push_str(&file_name);
    let extension_with_period = ".".to_string() + &file_extension;
    path.push_str(&extension_with_period);
    if let Ok(_src) = std::fs::File::open(path){
        info = new_audio_emitter_info(
            ga_resources, 
            audio_processor,
            file_name,
            file_extension,
            start_time,
            play_on_start,
            loopable,
            realtime_decoding
        );
    } 
    else {
        info = new_audio_emitter_info_no_resources(
            ga_resources, 
            realtime_decoding
        );
    }
    
    commands
    .spawn(Transform::IDENTITY)
    .insert(AudioEmitter{
        audio_processor: audio_processor as u8,
        info: info,
        update: false
    }).id()
}

/// Spawns a new AudioBus. Doesn't return an Entity id.
pub fn new_audio_bus (
    ga_resources: &mut ResMut<GibbyAudioResources>,
    commands : &mut Commands,
    audio_processor : u8,
    id: u8,
    send_id: u8,
    volume: f32,
    output: AudioBusOutputType,
    effects: Vec<AudioEffect>,
) {
    let info = AudioBusInfo {
        id: id,
        send_id: send_id,
        volume: volume,
        hierarchy_level: 0,
        output: output,
        effects_vec_change: false,
        effects: effects,
    };
    commands.spawn(AudioBus{
        audio_processor: audio_processor,
        info: info.clone(),
        update: false
    });
    ga_resources.new_audio_bus_queue.push((audio_processor, info.clone()));    
}

/// Add AudioBusses to audio processors.
fn connect_busses_to_processors (
    mut ga_resources: ResMut<GibbyAudioResources>
){
    if let Some(bus) = ga_resources.new_audio_bus_queue.get(0){
        if ga_resources.audio_processor_count > bus.0 as i32 {
            let _ = ga_resources.bus_add_senders[bus.0 as usize].send(bus.1.clone());
        }
        let _ = ga_resources.new_audio_bus_queue.remove(0);
    }
}

/// Connects samples or decoders to AudioEmitters and sends samples and decoders to audio processors that need them.
fn connect_audio_resources_and_emitters(
    mut audio_emitter_query: Query<&mut AudioEmitter>,
    mut processor_data: ResMut<AudioProcessorData>,
    mut ga_resources: ResMut<GibbyAudioResources>,
) {
    let mut emitter_info_vec : Vec<AudioEmitterInfo> = Default::default();
    if ga_resources.update_emitter_audio_resources {
        ga_resources.update_emitter_audio_resources = false;
        for mut emitter in audio_emitter_query.iter_mut() {
            if emitter.info.res_id == None {
                if emitter.info.realtime_decoding {
                    for s in ga_resources.audio_decoder_names.iter().enumerate() { 
                        if emitter.info.res_name == *(s.1) {
                            emitter.info.res_id = Some(s.0 as u64);
                            //emitter.info.is_playing = true;
                            emitter.update = true;
                            if DEBUG_NEW_RESOURCES {
                                println!("Connect Decoder: {:?} > {:?} to Emitter: {:?}", s.0, emitter.info.res_name, emitter.info.id);
                            }
                            break;
                        }
                    }
                }
                else {
                    for s in ga_resources.audio_samples.iter().enumerate() { 
                        if emitter.info.res_name == s.1.name {
                            emitter.info.res_id = Some(s.0 as u64);
                            emitter.update = true;
                            if DEBUG_NEW_RESOURCES {
                                println!("Connect Samples: {:?} > {:?} to Emitter: {:?}", s.0, emitter.info.res_name, emitter.info.id);
                            }
                            break;
                        }
                    }
                }
            }
            emitter_info_vec.push(emitter.info.clone());
        }

        // Send Decoders to an audio processor if an emitter is using the decoder and is on that audio processor
        let mut new_decoders = ga_resources.new_audio_decoders_queue.clone();
        let new_decoders_count = new_decoders.len();
        for _decoder_index in 0..new_decoders_count {
            let mut found = false;
            if let Some(file_name) = new_decoders.get(0) {
                for emitter in audio_emitter_query.iter() {
                    if emitter.info.res_name == file_name.0 {
                        ga_resources = register_audio_decoder(ga_resources, file_name.0.clone(), file_name.1.clone());
                        let audio_decoder_id = ga_resources.audio_decoders.len() - 1;
                        found = true;
                        let audio_decoder: Option<AudioDecoder>;
                        let last_registered_decoder = ga_resources.audio_decoders.last();
                        if let Some(_registered_decoder_option) = last_registered_decoder {
                            ga_resources.audio_decoders.push(None);
                            audio_decoder = ga_resources.audio_decoders.swap_remove(audio_decoder_id);

                            if DEBUG_NEW_RESOURCES {
                                println!("Send Decoder: {:?} to Audio Processor: {:?}", audio_decoder_id, emitter.audio_processor);
                            }
                            let _ = ga_resources.new_audio_decoder_senders[emitter.audio_processor as usize].send((
                                audio_decoder_id as u64, // = res_id
                                audio_decoder));
                        }
                        break;
                    }
                }
            }
            if found {
                new_decoders.remove(0);
            }
        }

        if new_decoders.is_empty() {
            ga_resources.new_audio_decoders_queue_timeout = 0;
        }
        else {
            ga_resources.new_audio_decoders_queue_timeout += 1;
        }
        if ga_resources.new_audio_decoders_queue_timeout > 10 {
            ga_resources.new_audio_decoders_queue.clear();
            ga_resources.new_audio_decoders_queue_timeout = 0;
        }
        else {
            ga_resources.new_audio_decoders_queue = new_decoders;
        }

        // Send samples to an audio processor if an emitter is using those samples and is on that audio processor
        let mut new_samples = ga_resources.new_audio_samples_queue.clone();
        let new_samples_count = new_samples.len();
        for _decoder_index in 0..new_samples_count {
            let mut found = false;
            if let Some((processor, file_name, file_extension)) = new_samples.get(0) {
                let mut already_exists = 99999;
                for (sample_index, samples) in ga_resources.audio_samples.iter().enumerate() {
                    if samples.name == *file_name {
                        already_exists = sample_index;
                        break;
                    }
                }
                if already_exists == 99999 {
                    found = true;
                    ga_resources = register_audio_resource(ga_resources, file_name.clone(), file_extension.clone());
                    if let Some(new_audio_asset_sender) = ga_resources.new_audio_asset_senders.get(*processor) {
                        //register_audio_resource adds the samples to the end of audio_samples, so we need the last sample
                        let last_registered_samples = ga_resources.audio_samples.last();
                        if let Some(registered_samples) = last_registered_samples {
                            processor_data.audio_processor_samples[*processor].push(ga_resources.audio_samples.len() - 1);
                            if DEBUG_NEW_RESOURCES {
                                println!("Send New Samples: {:?} to Audio Processor: {:?}", ga_resources.audio_samples.len() - 1, *processor);
                            }
                            let _ = new_audio_asset_sender.send((
                                (ga_resources.audio_samples.len() - 1) as u64, // = res_id
                                registered_samples.data.clone(), 
                                registered_samples.channels, 
                                registered_samples.rate));
                        }
                    }
                }
                else {
                    if let Some(new_audio_asset_sender) = ga_resources.new_audio_asset_senders.get(*processor) {
                        if let Some(registered_samples) = ga_resources.audio_samples.get(already_exists) {
                            if processor_data.audio_processor_samples[*processor].contains(&already_exists) == false {
                                found = true;
                                processor_data.audio_processor_samples[*processor].push(already_exists);
                                if DEBUG_NEW_RESOURCES {
                                    println!("Send Existing Samples: {:?} to Audio Processor: {:?}", already_exists, *processor);
                                }
                                let _ = new_audio_asset_sender.send((
                                    already_exists as u64, // = res_id
                                    registered_samples.data.clone(), 
                                    registered_samples.channels, 
                                    registered_samples.rate));
                            }
                        }
                    }
                }
            }
            if found {
                new_samples.remove(0);
            }
        }

        if new_samples.is_empty() {
           ga_resources. new_audio_samples_queue_timeout = 0;
        }
        else {
            ga_resources.new_audio_samples_queue_timeout += 1;
        }
        if ga_resources.new_audio_samples_queue_timeout > 10 {
            ga_resources.new_audio_samples_queue.clear();
            ga_resources.new_audio_samples_queue_timeout = 0;
        }
        else {
            ga_resources.new_audio_samples_queue = new_samples;
        }

        gather_unused_audio_resources (&mut ga_resources, emitter_info_vec, false);
    }

}

/// Find all audio resources that are not being used in an audio processor and optionally delete them.
fn gather_unused_audio_resources(
    ga_resources: &mut ResMut<GibbyAudioResources>,
    audio_emitters: Vec<AudioEmitterInfo>,
    delete_unused: bool
) {
    let mut unused_decoders: Vec<usize> = Default::default();
    let mut unused_samples: Vec<usize> = Default::default();
    for (index, decoder_name) in ga_resources.audio_decoder_names.iter().enumerate() {
        let mut found_emitter_using_this_decoder = false;
        for emitter in &audio_emitters {
            if *decoder_name == emitter.res_name && emitter.realtime_decoding {
                found_emitter_using_this_decoder = true;
                break;
            }
        }
        if found_emitter_using_this_decoder {
            break;
        }
        unused_decoders.push(index);
    }
    for (index, _samples) in ga_resources.audio_samples.iter().enumerate() {
        let mut found_emitter_using_these_samples = false;
        for emitter in &audio_emitters {
            if let Some(res_id) = emitter.res_id {
                if res_id == index as u64 && emitter.realtime_decoding == false {
                    found_emitter_using_these_samples = true;
                    break;
                }
            }
        }
        if found_emitter_using_these_samples {
            break;
        }
        unused_samples.push(index);
    }

    unused_samples.reverse();
    unused_decoders.reverse();

    if delete_unused {
        for index in &unused_samples {
            let _ = ga_resources.audio_samples.remove(*index);
        }
        for index in &unused_decoders {
            let _ = ga_resources.audio_decoders.remove(*index);
        }
        for index in &unused_decoders {
            let _ = ga_resources.audio_decoder_names.remove(*index);
        }
    }

    if DEBUG_GATHER_UNUSED_RESOURCES {
        println!("Number of unused audio samples: {:?}", unused_samples.len());
        println!("Number of unused audio decoders: {:?}", unused_decoders.len());
    }
    
}

// Below this point is code used to get audio samples through the symphonia crate.

/// Predecode audio samples from a file and return those samples.
fn read_file_for_samples(file_name : String, file_extension : String) -> (Vec<f32>, u8, u32) {
    let mut path: String = "assets/".to_string();
    path.push_str(&file_name);
    let extension_with_period = ".".to_string() + &file_extension;
    path.push_str(&extension_with_period);

    // Open the media source.
    let src = std::fs::File::open(path).expect("failed to open media");

    // Create the media source stream.
    let mss = MediaSourceStream::new(Box::new(src), Default::default());

    // Create a probe hint using the file's extension. [Optional]
    let mut hint = Hint::new();
    hint.with_extension(&file_extension);

    // Use the default options for metadata and format readers.
    let meta_opts: MetadataOptions = Default::default();
    let fmt_opts: FormatOptions = Default::default();

    // Probe the media source.
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &fmt_opts, &meta_opts)
        .expect("unsupported format");

    // Get the instantiated format reader.
    let mut format: Box<dyn FormatReader> = probed.format;

    // Find the first audio track with a known (decodeable) codec.
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .expect("no supported audio tracks");

    // Use the default options for the decoder.
    let dec_opts: DecoderOptions = Default::default();

    // Create a decoder for the track
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &dec_opts)
        .expect("unsupported codec");

    // Store the track identifier, it will be used to filter packets.
    let track_id = track.id;

    let mut my_vec : Vec<f32> = Default::default();
    let mut loops : i32 = 0;
    let mut channel_count : u8 = 0;
    let mut sample_rate : u32 = 0;

    // The decode loop.
    loop {
        // Get the next packet from the media format.
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::ResetRequired) => {
                // The track list has been changed. Re-examine it and create a new set of decoders,
                // then restart the decode loop. This is an advanced feature and it is not
                // unreasonable to consider this "the end." As of v0.5.0, the only usage of this is
                // for chained OGG physical streams.

                //println!("RESET");
                break;

                //unimplemented!();
            }
            Err(_err) => {
                // A unrecoverable error occurred, halt decoding.

                //println!("PANIC");
                break;
                //panic!("{}", err);
            }
        };

        // Consume any new metadata that has been read since the last packet.
        while !format.metadata().is_latest() {
            // Pop the old head of the metadata queue.
            format.metadata().pop();

            // Consume the new metadata at the head of the metadata queue.
        }

        // If the packet does not belong to the selected track, skip over it.
        if packet.track_id() != track_id {
            continue;
        }
        
        // Decode the packet into audio samples.
        match decoder.decode(&packet) {
            Ok(_decoded) => {

                if loops == 0{
                    if _decoded.spec().channels.contains(Channels::FRONT_RIGHT){
                        channel_count = 2;
                    }
                    else{
                        channel_count = 1;
                    }
                    sample_rate = _decoded.spec().rate;
                }

                // Consume the decoded audio samples (see below).
                if _decoded.spec().channels.contains(Channels::FRONT_LEFT){
                    let mut my_samples : SampleBuffer<f32> = SampleBuffer::new(_decoded.capacity() as u64, *_decoded.spec());
                    my_samples.copy_interleaved_ref(_decoded);
                    let my_slice = my_samples.samples();
                    my_vec.extend_from_slice(my_slice);
                }
            }
            Err(Error::IoError(_)) => {
                // The packet failed to decode due to an IO error, skip the packet.
                continue;
            }
            Err(Error::DecodeError(_)) => {
                // The packet failed to decode due to invalid data, skip the packet.
                continue;
            }
            Err(err) => {
                // An unrecoverable error occurred, halt decoding.
                panic!("{}", err);
            }
        }
        loops += 1;
    }

    //println!("Sample Count: {}, Channel Count: {}, Sample Rate: {}, Estimated Audio File Lenght: {}",
    //    my_vec.len(), channel_count, sample_rate, ((my_vec.len() as f32)/(channel_count as f32))/(sample_rate as f32));

    let mut my_vec_2 : Vec<f32> = Default::default();
    let mut current : i32 = 0;
    for thing in my_vec.iter(){
        if current % 2 == 0{
            my_vec_2.push(*thing);
            my_vec_2.push(*thing);
        }
        current += 1;
    }

    return (my_vec, channel_count, sample_rate);

}

/// Collect audio decoding stuff from a file and return them to build an AudioDecoder.
fn read_file_for_decoder(file_name : String, file_extension : String, get_length : bool) -> (Box<dyn Decoder>, Box<dyn FormatReader>, u8, u32, u32, u32) {
    let mut path: String = "assets/".to_string();
    path.push_str(&file_name);
    let extension_with_period = ".".to_string() + &file_extension;
    path.push_str(&extension_with_period);

    // Open the media source.
    let src = std::fs::File::open(path).expect("failed to open media");

    // Create the media source stream.
    let mss = MediaSourceStream::new(Box::new(src), Default::default());

    // Create a probe hint using the file's extension. [Optional]
    let mut hint = Hint::new();
    hint.with_extension(&file_extension);

    // Use the default options for metadata and format readers.
    let meta_opts: MetadataOptions = Default::default();
    let fmt_opts: FormatOptions = Default::default();

    // Probe the media source.
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &fmt_opts, &meta_opts)
        .expect("unsupported format");

    // Get the instantiated format reader.
    let mut format: Box<dyn FormatReader> = probed.format;

    // Find the first audio track with a known (decodeable) codec.
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .expect("no supported audio tracks");


    // Use the default options for the decoder.
    let dec_opts: DecoderOptions = Default::default();

    // Create a decoder for the track.
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &dec_opts)
        .expect("unsupported codec");

    // Store the track identifier, it will be used to filter packets.
    let track_id = track.id;
    let mut channel_count : u8 = 0;
    let mut sample_rate : u32 = 0;
    let mut my_vec: Vec<f32> = Default::default();

    if let Ok(packet) = format.next_packet() {
        // Consume any new metadata that has been read since the last packet.
        while !format.metadata().is_latest() {
            // Pop the old head of the metadata queue.
            format.metadata().pop();
            // Consume the new metadata at the head of the metadata queue.
        }

        if let Ok(_decoded) = decoder.decode(&packet){
            if _decoded.spec().channels.contains(Channels::FRONT_RIGHT){
                channel_count = 2;
            }
            else{
                channel_count = 1;
            }
            sample_rate = _decoded.spec().rate;
        }

        let _ = format.seek(symphonia::core::formats::SeekMode::Coarse,
            symphonia::core::formats::SeekTo::TimeStamp { ts: 0, track_id: track_id});
        decoder.reset();

        if get_length {
            loop {
                let packet = match format.next_packet() {
                    Ok(packet) => packet,
                    Err(Error::ResetRequired) => {
                        break;
                    }
                    Err(_err) => {
                        break;
                    }
                };
                while !format.metadata().is_latest() {
                    format.metadata().pop();
                }
                if packet.track_id() != track_id {
                    continue;
                } 
                match decoder.decode(&packet) {
                    Ok(_decoded) => {
                        if _decoded.spec().channels.contains(Channels::FRONT_LEFT){
                            let mut my_samples : SampleBuffer<f32> = SampleBuffer::new(_decoded.capacity() as u64, *_decoded.spec());
                            my_samples.copy_interleaved_ref(_decoded);
                            let my_slice = my_samples.samples();
                            my_vec.extend_from_slice(my_slice);
                        }
                    }
                    Err(Error::IoError(_)) => {
                        continue;
                    }
                    Err(Error::DecodeError(_)) => {
                        continue;
                    }
                    Err(_err) => {
                        break;
                    }
                }
            }

            let _ = format.seek(symphonia::core::formats::SeekMode::Coarse,
                symphonia::core::formats::SeekTo::TimeStamp { ts: 0, track_id: track_id});
            decoder.reset();
        }
    }

    return (decoder, format, channel_count, sample_rate, track_id, my_vec.len() as u32);

}

/// Decode audio from an AudioDecoder and return audio samples.
fn decode_audio(audio_decoder : &mut AudioDecoder) -> (Vec<f32>, bool) {
    let mut my_vec : Vec<f32> = Default::default();
    let mut end_of_audio : bool = false;
    // The decode loop.
    loop {
        // Get the next packet from the media format.
        let packet = match audio_decoder.format.next_packet() {
            Ok(packet) => packet,
            Err(Error::ResetRequired) => {
                break;
            }
            Err(_err) => {
                //println!("PANIC");
                end_of_audio = true;
                break;
            }
        };

        // Consume any new metadata that has been read since the last packet.
        while !audio_decoder.format.metadata().is_latest() {
            // Pop the old head of the metadata queue.
            audio_decoder.format.metadata().pop();

            // Consume the new metadata at the head of the metadata queue.
        }

        // If the packet does not belong to the selected track, skip over it.
        if packet.track_id() != audio_decoder.track {
            continue;
        }
        
        // Decode the packet into audio samples.
        match audio_decoder.decoder.decode(&packet) {
            Ok(_decoded) => {
                // Consume the decoded audio samples (see below).
                if _decoded.spec().channels.contains(Channels::FRONT_LEFT){
                    let mut my_samples : SampleBuffer<f32> = SampleBuffer::new(_decoded.capacity() as u64, *_decoded.spec());
                    my_samples.copy_interleaved_ref(_decoded);
                    let my_slice = my_samples.samples();
                    my_vec.extend_from_slice(my_slice);
                }
            }
            Err(Error::IoError(_)) => {
                // The packet failed to decode due to an IO error, skip the packet.
                continue;
            }
            Err(Error::DecodeError(_)) => {
                // The packet failed to decode due to invalid data, skip the packet.
                continue;
            }
            Err(_err) => {
                // An unrecoverable error occurred, halt decoding.
                //println!("PANIC");
                end_of_audio = true;
                break;
            }
        }
        if my_vec.is_empty() == false {
            break;
        }
    }

    return (my_vec, end_of_audio);

}
