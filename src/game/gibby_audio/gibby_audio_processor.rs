use bevy:: {
    math::{FloatPow, ops::{powf}, },
    prelude::*
};

use symphonia::core::{units::Time};

use bevy::platform::collections::HashMap;
use crossbeam_channel::{Receiver, Sender};
use rand::{RngExt};
use realfft::RealFftPlanner;
use realfft::num_complex::Complex;

use crate::gibby_audio::AudioDecoder;
use crate::gibby_audio::AudioEmitterInfo;
use crate::gibby_audio::AudioBusInfo;
use crate::gibby_audio::AudioProcessorOutputType;
use crate::gibby_audio::AttenuationType;
use crate::gibby_audio::AudioEffect;
use crate::gibby_audio::SampleInterpolation;
use crate::gibby_audio::AudioBusOutputType;
use crate::gibby_audio::AudioProcessorClear;
use crate::gibby_audio::decode_audio;
use crate::gibby_audio::BUFFER_SIZE;

const MAX_EMITTERS: usize = 128;
const MAX_SAMPLES: usize = 128;
const MAX_DECODERS: usize = 128;
const MAX_REAL_VOICES: usize = 32;

const DEBUG_PLAY_STATUS: bool = true;

/// This function is the logic behind the audio processor and runs continuously waiting for requests for audio buffers.

//pub(super) async fn async_audio_processor(
pub(super) fn async_audio_processor(
    task_completion_senders: Sender<[f32; BUFFER_SIZE]>,
    emitter_feedback_sender: Sender<(u64, (bool, f32))>,
    reset_request_receiver: Receiver<AudioProcessorClear>,
    task_request_receiver: Receiver<bool>,
    emitter_update_receiver: Receiver<AudioEmitterInfo>,
    emitter_add_receiver: Receiver<AudioEmitterInfo>,
    emitter_remove_receiver: Receiver<u64>,
    bus_update_receiver: Receiver<AudioBusInfo>,
    bus_add_receiver: Receiver<AudioBusInfo>,
    bus_remove_receiver: Receiver<u8>,
    emitter_position_receiver: Receiver<(u64, Vec3)>,
    listener_position_reciever: Receiver<(Vec3, Vec3, Vec3, Vec3)>,
    new_audio_asset_receiver: Receiver<(u64, Vec<f32>, u8, u32)>,
    new_audio_decoder_receiver: Receiver<(u64, Option<AudioDecoder>)>,
)
{

    let mut create_buffer = false;
    let mut buffer_progress = 0;

    let mut bus_buffers: Vec<[f32; BUFFER_SIZE / 4]> = Default::default();
    let mut out_buffer: Vec<[f32; BUFFER_SIZE]> = Default::default();
    out_buffer.push([0.0; BUFFER_SIZE]);
    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
    bus_buffers.push([0.0; BUFFER_SIZE / 4]);

    // Audio Resources
    let mut all_audio_samples: Vec<(Vec<f32>, u8, u32)> = Default::default();
    let mut all_audio_decoders: Vec<AudioDecoder> = Default::default();
    let mut all_audio_decoders_lookups: Vec<usize> = Default::default();
    let mut all_current_decoded_audio_samples: Vec<Vec<f32>> = Default::default();

    // Extra Delay buffer used for reverb for feedback in the delay.
    let mut all_reverb_buffers: Vec<Vec<Vec<f32>>> = Default::default();
    // The Delay buffer used by multiple effects: reverb, chorus, delay, widen, and pitchshifter.
    let mut all_delay_buffers: Vec<Vec<Vec<f32>>> = Default::default();
    // Extra buffers holding audio used in the 4 FFT windows. (4 because we offset each window by 1/4 the window size)
    let mut all_fft_buffers: Vec<Vec<Vec<f32>>> = Default::default();
    // Buffer holds only the past 3 samples per channel for the various pass filters.
    let mut all_filter_buffers: Vec<Vec<[f32; 6]>> = Default::default();
    // Buffer holds a single changing variable. Used in chorus and pitchshifter.
    let mut all_oscillation_times: Vec<Vec<f32>> = Default::default();
    // Buffer for a low-pass filter in the hrtf effect.
    let mut all_hrtf_buffers: Vec<[f32; 2]> = Default::default();
    // Buffer for a low-pass filter in the frequency_attenuation effect.
    let mut all_frequency_attenuation_buffers: Vec<[f32; 2]> = Default::default();

    // Update AudioEmitters from this audio processor
    let mut feedback_statuses: Vec<(bool, bool, f32)> = Default::default();
    let mut feedback_statuses_updated = 0;
    let mut feedback_statuses_count = 0;

    // Ounce the maximum size on these Vectors is reached, we
    // cann't add anything more and may have to reset if there is unuesd space
    all_audio_samples.resize(MAX_SAMPLES, (Vec::new(), 0, 0));
    all_audio_decoders_lookups.resize(MAX_DECODERS, 0);
    all_current_decoded_audio_samples.resize(MAX_DECODERS, Vec::new());

    all_reverb_buffers.resize(MAX_EMITTERS, Vec::new());
    all_delay_buffers.resize(MAX_EMITTERS, Vec::new());
    all_fft_buffers.resize(MAX_EMITTERS * 4, Vec::new());
    all_filter_buffers.resize(MAX_EMITTERS * 2, Vec::new());//[0.0; 6]);
    all_oscillation_times.resize(MAX_EMITTERS, Vec::new());

    all_hrtf_buffers.resize(MAX_EMITTERS, [0.0; 2]);
    all_frequency_attenuation_buffers.resize(MAX_EMITTERS, [0.0; 2]);
    feedback_statuses.resize(MAX_EMITTERS, (false, false, 0.0));

    let mut bus_reverb_buffers: HashMap<u8, Vec<Vec<f32>>> = Default::default();
    let mut bus_delay_buffers: HashMap<u8, Vec<Vec<f32>>> = Default::default();
    let mut bus_fft_buffers: HashMap<u8, Vec<Vec<f32>>> = Default::default();
    let mut bus_filter_buffers: HashMap<u8, Vec<[f32; 6]>> = Default::default();
    let mut bus_oscillation_times: HashMap<u8, Vec<f32>> = Default::default();

    let mut bus_delay_buffer: Vec<Vec<f32>> = Default::default();
    let mut bus_reverb_buffer: Vec<Vec<f32>> = Default::default();
    bus_delay_buffer.push(Vec::new());
    bus_reverb_buffer.push(Vec::new());

    let mut audio_emitters_map: Vec< 
    (i32, AudioEmitterInfo,
        Vec3, Vec3,
        f64, f64, f64,
        f32, f32, f32, f32, f32, f32, f32, f32,
        f32, usize, bool)> = Default::default();
        
    audio_emitters_map.resize(MAX_EMITTERS, (
        -1, // id, starts at -1 which signifies that this emitter is unassigned.
        AudioEmitterInfo::default(), // all other emitter info
        Vec3::ZERO, // current emitter position
        Vec3::ZERO, // previous emitter position, used to calculate doppler effect by getting the difference between this and the current position.
        0.0, // the dopler level
        0.0, 0.0, // emitter progress (relative to the whole audio file), emitter decoded progress (relative to the current decoded samples)
        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, // Strength of each audio channel
        0.0, // previous mono result is the result of the last left channel used if we don't have a right channel or not stereo processing.
        0, // number of samples in the delay buffer, we check this when draining buffers after the emitter stoped playing to make sure enough time has passed to clear the buffers.
        false // Used to know if the end of the audio file / end position has been reached when decoding audio.
    ));
    
    let mut total_emitters = 0;
    let mut total_samples = 0;

    let mut audio_bus_map:HashMap<u8, AudioBusInfo> = Default::default();

    let mut listener_position: Vec3 = Vec3::ZERO;
    let mut listener_last_position: Vec3 = Vec3::ZERO;
    let mut listener_right: Vec3 = Vec3::ZERO;
    let mut listener_forward: Vec3 = Vec3::ZERO;
    let mut listener_up: Vec3 = Vec3::ZERO;

    let mut playing_toggle: Vec<u16> = Default::default();
    let mut play_position_changed: Vec<u16> = Default::default();
    let mut play_new_position: Vec<f64> = Default::default();

    playing_toggle.resize(MAX_EMITTERS, 0);
    play_position_changed.resize(MAX_EMITTERS, 0);
    play_new_position.resize(MAX_EMITTERS, 0.0);

    let mut sorted_emitter_signals: Vec<(
        f32, f32, f32, f32, //(left, center, rear-left, side-left) or (right, subwoofer, rear-right side-right)
        f32, // send percent - how much of the signal to send
        usize // send id - which bus to send this signal
    )> = Default::default();
    // Vec of all unique priority levels that is sorted
    let mut sorted_emitter_priority_levels: Vec<u8> = Default::default();
    let mut reorder_priority_levels = 0;

    // Prioritize emitters since we only play <= MAX_REAL_VOICES, number of emitters at ounce.
    let mut prioritized_emitters: Vec<usize> = Default::default();
    let mut emitter_current_priority_rank: Vec<usize> = Default::default();
    let mut raw_sample_volumes: Vec<f32> = Default::default();
    let mut reorder_prioritized_emitters_countdown = 0;

    prioritized_emitters.resize(MAX_EMITTERS, 0);
    emitter_current_priority_rank.resize(MAX_EMITTERS, 0);
    raw_sample_volumes.resize(MAX_EMITTERS, 0.0);

    let mut update_bus_hierarchy = false;
    let mut deepest_bus_hierarchy_level = 0;

    let mut emitter_channel = 0;
    let mut current_non_real_voice_emitter = 0.0;

    let mut clearing_loops = 0;
    let mut clear_unused_resources = false;


    loop{

        // MasterDecoder requesting new audio buffer
        for msg in task_request_receiver.try_iter() {
            if msg == true{
                if clearing_loops < 2 {
                    create_buffer = true;
                }
            }
        }

        // Reset this Audio Processor
        for msg in reset_request_receiver.try_iter() {
            if msg == AudioProcessorClear::Everything{
                clearing_loops = 1;
            }
            if msg == AudioProcessorClear::UnusedResources {
                clear_unused_resources = true;
            }
        }

        // If begin clearing, we want to pause listening to crossbeam_channels
        if clearing_loops == 0 {

            // Get Listener position and direction info
            for msg in listener_position_reciever.try_iter() {
                listener_last_position = listener_position;
                listener_position = msg.0;
                listener_right = msg.1;
                listener_forward = msg.2;
                listener_up = msg.3;
            }

            // Add an Emitter to this audio processor
            for msg in emitter_add_receiver.try_iter() {

                if total_emitters >= MAX_EMITTERS {
                    continue;
                }

                let start_time: f32 = msg.play_position;
                let mut rate = 44100;

                if let Some(res_id) = msg.res_id {
                    if msg.realtime_decoding {
                        if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                            if sample_data.0.len() > 0 {
                                rate = sample_data.2;
                            }
                        }
                    }
                    else {
                        if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                            if let Some(decoder_data) = all_audio_decoders.get(*decoder_data_index) {
                                rate = decoder_data.rate;
                            }
                        }
                    }
                }

                // Create buffers for audio effects
                for effect in &msg.effects {

                    if matches!(*effect, AudioEffect::Reverb { .. }) {
                        if let Some(buffer_vec) = all_reverb_buffers.get_mut(msg.id as usize){
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                        }
                    }

                    if matches!(*effect, AudioEffect::PitchShifter { .. }) {
                        if let Some(buffer_vec) = all_fft_buffers.get_mut(msg.id as usize){
                            for _x in 0..4 {
                                buffer_vec.push(Vec::new());
                            }
                        }
                        if let Some(buffer_vec) = all_oscillation_times.get_mut(msg.id as usize){
                            buffer_vec.push(0.0);
                        }
                    }

                    if matches!(*effect, AudioEffect::Chorus { .. }) {
                        if let Some(buffer_vec) = all_oscillation_times.get_mut(msg.id as usize){
                            buffer_vec.push(0.0);
                        }
                    }

                    if matches!(*effect, AudioEffect::Chorus { .. }) ||
                    matches!(*effect, AudioEffect::Delay { .. }) ||
                    matches!(*effect, AudioEffect::Widen { .. }) ||
                    matches!(*effect, AudioEffect::PitchShifter { .. }) {
                        if let Some(buffer_vec) = all_delay_buffers.get_mut(msg.id as usize){
                            buffer_vec.push(Vec::new());
                        }
                    }

                    if matches!(*effect, AudioEffect::LowPass { .. }) ||
                    matches!(*effect, AudioEffect::HighPass { .. }) ||
                    matches!(*effect, AudioEffect::BandPass { .. }) ||
                    matches!(*effect, AudioEffect::Notch { .. }) ||
                    matches!(*effect, AudioEffect::AllPass { .. }) ||
                    matches!(*effect, AudioEffect::PeakingEQ { ..}) ||
                    matches!(*effect, AudioEffect::LowShelf { .. }) ||
                    matches!(*effect, AudioEffect::HighShelf { .. }){
                        if let Some(buffer_vec) = all_filter_buffers.get_mut(msg.id as usize){
                            buffer_vec.push([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                            buffer_vec.push([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }

                audio_emitters_map[msg.id as usize] = ( msg.id as i32,
                    msg.clone(), //emitter_info
                    Vec3::new(-99999.0,-99999.0,-99999.0), //emitter_pos
                    Vec3::new(-99999.0,-99999.0,-99999.0), //emitter_last_pos
                    0.0, //emitter_doppler
                    (start_time * rate as f32) as f64, //emitter_progress
                    0.0, //emitter_decoded_progress
                    0.0, //emitter_left,
                    0.0, //emitter_right,
                    0.0, //emitter_center,
                    0.0, //emitter_subwoofer,
                    0.0, //emitter_back_left,
                    0.0, //emitter_back_right,
                    0.0, //emitter_side_left,
                    0.0, //emitter_side_right,
                    0.0, //emitter_previous_mono_result,
                    0,   //emitter_delayed_samples
                    false);          

                feedback_statuses_count += 1;
                total_emitters += 1;
                reorder_priority_levels = 0;
                reorder_prioritized_emitters_countdown = 0;
            }

            // Update Emitter Info
            for msg in emitter_update_receiver.try_iter() {
                if let Some(info) = audio_emitters_map.get_mut(msg.id as usize) {
                    if msg.play_position_change {
                        if let Some(val) = play_position_changed.get_mut(msg.id as usize) {
                            *val = 1;
                        }
                        if let Some(val) = play_new_position.get_mut(msg.id as usize) {
                            *val = msg.play_position as f64;
                        }
                    }

                    // Clear existing effects buffers
                    if msg.effects_vec_change {
                        if let Some(buffer_vec) = all_reverb_buffers.get_mut(msg.id as usize){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = all_delay_buffers.get_mut(msg.id as usize){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = all_fft_buffers.get_mut(msg.id as usize){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = all_oscillation_times.get_mut(msg.id as usize){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = all_filter_buffers.get_mut(msg.id as usize){
                            buffer_vec.clear();
                        }
                    }

                    // Create new buffers for effects now they have been cleared out
                    if msg.effects_vec_change {

                        for effect in &msg.effects {
                            
                            if matches!(*effect, AudioEffect::Reverb { .. }) {
                                if let Some(buffer_vec) = all_reverb_buffers.get_mut(msg.id as usize){
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                }
                            }
                        
                            if matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = all_fft_buffers.get_mut(msg.id as usize){
                                    for _x in 0..4 {
                                        buffer_vec.push(Vec::new());
                                    }
                                }
                            }

                            if matches!(*effect, AudioEffect::Chorus { .. }) ||
                            matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = all_oscillation_times.get_mut(msg.id as usize){
                                    buffer_vec.push(0.0);
                                }
                            }

                            if matches!(*effect, AudioEffect::Chorus { .. }) ||
                            matches!(*effect, AudioEffect::Delay { .. }) ||
                            matches!(*effect, AudioEffect::Widen { .. }) ||
                            matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = all_delay_buffers.get_mut(msg.id as usize){
                                    buffer_vec.push(Vec::new());
                                }
                            }

                            if matches!(*effect, AudioEffect::LowPass { .. }) ||
                            matches!(*effect, AudioEffect::HighPass { .. }) ||
                            matches!(*effect, AudioEffect::BandPass { .. }) ||
                            matches!(*effect, AudioEffect::Notch { .. }) ||
                            matches!(*effect, AudioEffect::AllPass { .. }) ||
                            matches!(*effect, AudioEffect::PeakingEQ { .. }) ||
                            matches!(*effect, AudioEffect::LowShelf { .. }) ||
                            matches!(*effect, AudioEffect::HighShelf { .. }) {
                                if let Some(buffer_vec) = all_filter_buffers.get_mut(msg.id as usize){
                                    buffer_vec.push([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                                    buffer_vec.push([0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
                                }
                            }
                        }

                    }

                    if info.1.priority != msg.priority {
                        reorder_priority_levels = 0;
                    }

                    if info.1.is_playing != msg.is_playing {
                        if DEBUG_PLAY_STATUS {
                            println!("Is Playing: {:?} Set to: {:?} ", msg.res_name, msg.is_playing);
                        }
                        reorder_prioritized_emitters_countdown = 0;
                        if let Some(playing_toggle_value) = playing_toggle.get_mut(msg.id as usize) {
                            *playing_toggle_value = 1;
                        }
                    }

                    info.1 = msg;
                }
            }

            // Update Emitter's position
            for msg in emitter_position_receiver.try_iter() {
                if let Some(info) = audio_emitters_map.get_mut(msg.0 as usize) {
                    if info.2 != Vec3::ONE * -99999.0 {
                        info.3 = info.2
                    }
                    else {
                        info.3 = msg.1
                    }
                    info.2 = msg.1
                }
            }
            
            // Remove an Emitter from this audio processor
            for msg in emitter_remove_receiver.try_iter() {
                audio_emitters_map[msg as usize].0 = -1;
                total_emitters -= 1;
                feedback_statuses_count -= 1;
                reorder_priority_levels = 0;
            }

            // Add new Audio Sample Data
            for msg in new_audio_asset_receiver.try_iter() {
                if total_samples >= MAX_SAMPLES {
                    continue;
                }
                let mut my_vec_2 : Vec<f32> = Default::default();
                for thing in msg.1.iter(){
                    my_vec_2.push(*thing);
                }
                total_samples += 1;
                all_audio_samples[msg.0 as usize] = (my_vec_2, msg.2, msg.3);
                
                // If the play position on an emitter is set without knowing its audio resource's 
                // playback rate, now we can set it correctly.
                for emitter in audio_emitters_map.iter_mut() {
                    if let Some(res_id) = emitter.1.res_id {
                        if msg.0 == res_id {
                            if emitter.1.realtime_decoding == false{
                                emitter.5 /= 44100.0;
                                emitter.5 *= msg.3 as f64;
                            }
                        }
                    }
                }
            }

            // Add new Audio Decoder Data
            for msg in new_audio_decoder_receiver.try_iter() {
                if msg.0 as usize >= MAX_DECODERS {
                    continue;
                }
                all_audio_decoders.push(msg.1.unwrap());
                all_audio_decoders_lookups[msg.0 as usize] = all_audio_decoders.len() - 1;
                all_current_decoded_audio_samples[msg.0 as usize] = Vec::new();

                // If the play position on an emitter is set without knowing its audio resource's 
                // playback rate, now we can set it correctly.
                for emitter in audio_emitters_map.iter_mut() {
                    if let Some(res_id) = emitter.1.res_id {
                        if msg.0 == res_id {
                            if emitter.1.realtime_decoding{
                                emitter.5 /= 44100.0;
                                emitter.5 *= all_audio_decoders[all_audio_decoders.len() - 1].rate  as f64;
                            }
                        }
                    }
                }
            }

            let mut number_of_busses_changed = false;
            // Add an Audio Bus to this audio processor
            for msg in bus_add_receiver.try_iter() {
                bus_oscillation_times.insert(msg.id, Vec::new());
                bus_reverb_buffers.insert(msg.id, Vec::new());
                bus_delay_buffers.insert(msg.id, Vec::new());
                bus_fft_buffers.insert(msg.id, Vec::new());

                // Create buffers for audio effects
                let mut filter_buffer_vec: Vec<[f32; 6]> = Default::default();
                for effect in &msg.effects {

                    if matches!(*effect, AudioEffect::Reverb { .. }) {
                        if let Some(buffer_vec) = bus_reverb_buffers.get_mut(&msg.id){
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                        }
                    }

                    if matches!(*effect, AudioEffect::PitchShifter { .. }) {
                        if let Some(buffer_vec) = bus_fft_buffers.get_mut(&msg.id){
                            for _x in 0..16 {
                                buffer_vec.push(Vec::new());
                            }
                        }
                        if let Some(buffer_vec) = bus_oscillation_times.get_mut(&msg.id){
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                        }
                    }

                    if matches!(*effect, AudioEffect::Chorus { .. }) {
                        if let Some(buffer_vec) = bus_oscillation_times.get_mut(&msg.id){
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                            buffer_vec.push(0.0);
                        }
                    }

                    if matches!(*effect, AudioEffect::Chorus { .. }) ||
                    matches!(*effect, AudioEffect::Delay { .. }) ||
                    matches!(*effect, AudioEffect::Widen { .. }) ||
                    matches!(*effect, AudioEffect::PitchShifter { .. }) {
                        if let Some(buffer_vec) = bus_delay_buffers.get_mut(&msg.id){
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                            buffer_vec.push(Vec::new());
                        }
                    }

                    if matches!(*effect, AudioEffect::LowPass { .. }) ||
                    matches!(*effect, AudioEffect::HighPass { .. }) ||
                    matches!(*effect, AudioEffect::BandPass { .. }) ||
                    matches!(*effect, AudioEffect::Notch { .. }) ||
                    matches!(*effect, AudioEffect::AllPass { .. }) ||
                    matches!(*effect, AudioEffect::PeakingEQ { ..}) ||
                    matches!(*effect, AudioEffect::LowShelf { .. }) ||
                    matches!(*effect, AudioEffect::HighShelf { .. }){
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                        filter_buffer_vec.push([0.0; 6]);
                    }
                }
                bus_filter_buffers.insert(msg.id, filter_buffer_vec);

                audio_bus_map.insert(msg.id, msg);
                update_bus_hierarchy = true;
                number_of_busses_changed = true;
            }

            // Update Audio Bus Info
            for msg in bus_update_receiver.try_iter() {
                if let Some(info) = audio_bus_map.get_mut(&msg.id) {

                    // Clear existing effects buffers
                    if msg.effects_vec_change {
                        if let Some(buffer_vec) = bus_reverb_buffers.get_mut(&msg.id){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = bus_delay_buffers.get_mut(&msg.id){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = bus_fft_buffers.get_mut(&msg.id){
                            buffer_vec.clear();
                        }
                        if let Some(buffer_vec) = bus_oscillation_times.get_mut(&msg.id){
                            buffer_vec.clear();
                        }
                    }

                    // Create new buffers for effects now they have been cleared out
                    if msg.effects_vec_change {

                        let mut filter_buffer_vec: Vec<[f32; 6]> = Default::default();
                        for effect in &msg.effects {
                            
                            if matches!(*effect, AudioEffect::Reverb { .. }) {
                                if let Some(buffer_vec) = bus_reverb_buffers.get_mut(&msg.id){
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                }
                            }
                        
                            if matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = bus_fft_buffers.get_mut(&msg.id){
                                    for _x in 0..16 {
                                        buffer_vec.push(Vec::new());
                                    }
                                }
                            }

                            if matches!(*effect, AudioEffect::Chorus { .. }) ||
                            matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = bus_oscillation_times.get_mut(&msg.id){
                                    buffer_vec.push(0.0);
                                    buffer_vec.push(0.0);
                                    buffer_vec.push(0.0);
                                    buffer_vec.push(0.0);
                                }
                            }

                            if matches!(*effect, AudioEffect::Chorus { .. }) ||
                            matches!(*effect, AudioEffect::Delay { .. }) ||
                            matches!(*effect, AudioEffect::Widen { .. }) ||
                            matches!(*effect, AudioEffect::PitchShifter { .. }) {
                                if let Some(buffer_vec) = bus_delay_buffers.get_mut(&msg.id){
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                    buffer_vec.push(Vec::new());
                                }
                            }

                            if matches!(*effect, AudioEffect::LowPass { .. }) ||
                            matches!(*effect, AudioEffect::HighPass { .. }) ||
                            matches!(*effect, AudioEffect::BandPass { .. }) ||
                            matches!(*effect, AudioEffect::Notch { .. }) ||
                            matches!(*effect, AudioEffect::AllPass { .. }) ||
                            matches!(*effect, AudioEffect::PeakingEQ { .. }) ||
                            matches!(*effect, AudioEffect::LowShelf { .. }) ||
                            matches!(*effect, AudioEffect::HighShelf { .. }) {
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                                filter_buffer_vec.push([0.0; 6]);
                            }
                        }

                        if filter_buffer_vec.len() > 0 {
                            let _ = bus_filter_buffers.remove(&msg.id);
                            bus_filter_buffers.insert(msg.id, filter_buffer_vec.clone());
                        }

                    }

                    if info.send_id != msg.send_id {
                        update_bus_hierarchy = true;
                    }

                    *info = msg;
                }
            }

            // Remove an Audio Bus from this audio processor
            for msg in bus_remove_receiver.try_iter() {
                audio_bus_map.remove(&msg);
                number_of_busses_changed = true;
                update_bus_hierarchy = true;
            }

            if number_of_busses_changed {
                bus_buffers.clear();
                for _x in 0..audio_bus_map.len() {
                    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
                    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
                    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
                    bus_buffers.push([0.0; BUFFER_SIZE / 4]);
                }
            }
        }

        // Set hierarchy levels on AudioBusses when hierarchy_level has been updated or when busses are added or removed.
        if update_bus_hierarchy {
            let mut setting_hierarchy_levels = true;
            deepest_bus_hierarchy_level = 0;
            let mut set_hierarchy_levels: Vec<bool> = vec![];
            set_hierarchy_levels.resize(audio_bus_map.len(), false);
            let mut new_hierarchy_levels: Vec<u8> = vec![];
            new_hierarchy_levels.resize(audio_bus_map.len(), 0);
            set_hierarchy_levels[0] = true;

            while setting_hierarchy_levels {
                setting_hierarchy_levels = false;
                for (_index, bus) in audio_bus_map.iter() {
                    if bus.id == 0 {
                        continue;
                    }
                    let mut send = bus.send_id;
                    if bus.send_id == bus.id {
                        send = 0;
                    }
                    if set_hierarchy_levels[send as usize] &&
                    new_hierarchy_levels[send as usize] == deepest_bus_hierarchy_level as u8 &&
                    new_hierarchy_levels[bus.id as usize] <= deepest_bus_hierarchy_level as u8 {
                        new_hierarchy_levels[bus.id as usize] = (deepest_bus_hierarchy_level + 1) as u8;
                        set_hierarchy_levels[bus.id as usize] = true;
                        setting_hierarchy_levels = true;
                    }
                }
                deepest_bus_hierarchy_level += 1;
            }

            for (bus_index, bus_info) in audio_bus_map.iter_mut() {
                bus_info.hierarchy_level = new_hierarchy_levels[*bus_index as usize];
            }
            update_bus_hierarchy = false;
        }


        // Used when resetting with 'PartialResetAndRestore'
        if clear_unused_resources {

            all_audio_samples.clear();
            all_audio_samples.resize(MAX_SAMPLES, (Vec::new(), 0, 0));

            all_audio_decoders.clear();
            all_audio_decoders_lookups.clear();
            all_audio_decoders_lookups.resize(MAX_DECODERS, 0);

            audio_emitters_map.clear();
            audio_emitters_map.resize(MAX_EMITTERS, (
                        -1, AudioEmitterInfo::default(),
                        Vec3::ZERO, Vec3::ZERO,
                        0.0, 0.0, 0.0,
                        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                        0.0, 0, false
                    ));

            audio_emitters_map.clear();
            audio_emitters_map.resize(MAX_EMITTERS, (
                        -1, AudioEmitterInfo::default(),
                        Vec3::ZERO, Vec3::ZERO,
                        0.0, 0.0, 0.0,
                        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                        0.0, 0, false
                    ));

            feedback_statuses_count = 0;
            feedback_statuses_updated = 0;
            total_emitters = 0;
      
            clear_unused_resources = false;
        }

        // Main audio processing logic
        if create_buffer{

            // If the master bus is stereo, use AudioProcessorOutputType::Stereo
            let mut audio_output_type = AudioProcessorOutputType::Surround;
            if let Some(bus) = audio_bus_map.get(&0){
                if bus.output == AudioBusOutputType::LR {
                    audio_output_type = AudioProcessorOutputType::Stereo;
                }
            }

            // Return 'play_position' and 'is_playing' to emitters, since the audio processor can change these fields
            if emitter_feedback_sender.is_empty() && feedback_statuses_updated >= feedback_statuses_count {
                for (index, status) in feedback_statuses.iter_mut().enumerate(){
                    let _ = emitter_feedback_sender.send((index as u64, (status.1, status.2)));
                    status.0 = false;
                }
                feedback_statuses_updated = 0;
            }

            // Reorder priority rankings of emitters based on if playing / distance to listener / loudness
            if reorder_prioritized_emitters_countdown <= 0 {
                if reorder_priority_levels >= total_emitters || prioritized_emitters.len() == 0{

                    prioritized_emitters.clear();
                    emitter_current_priority_rank.clear();
                    emitter_current_priority_rank.resize(MAX_EMITTERS, 0);

                    let mut e_priorities = [0; MAX_EMITTERS];
                    let mut e_positions = [Vec3::ZERO; MAX_EMITTERS];
                    let mut e_ids = [-1; MAX_EMITTERS];
                    let mut e_playing = [false; MAX_EMITTERS];
                    let mut e_volumes = [0.0; MAX_EMITTERS];
                    let mut e_maxs = [0.0; MAX_EMITTERS];

                    for (index,(
                        id,
                        emitter_info,
                        emitter_pos,
                        _emitter_last_pos,
                        _emitter_doppler,
                        _emitter_progress,
                        _emitter_decoded_progress,
                        _emitter_left,
                        _emitter_right,
                        _emitter_center,
                        _emitter_subwoofer,
                        _emitter_back_left,
                        _emitter_back_right,
                        _emitter_side_left,
                        _emitter_side_right,
                        _emitter_previous_mono_result,
                        _emitter_delayed_samples,
                        _emitter_end_of_audio))
                        in audio_emitters_map.iter_mut().enumerate() {

                            // Set rank values to 9999, which is purposely really big so it is not considered
                            if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                if *id < 0 || (emitter_info.is_playing == false && *playing_toggle_value == 0){
                                    emitter_current_priority_rank[index] = 9999;
                                    continue;
                                }

                            e_priorities[*id as usize] = emitter_info.priority;
                            e_positions[*id as usize] = *emitter_pos;
                            e_ids[*id as usize] = *id;
                            e_playing[*id as usize] = emitter_info.is_playing;
                            e_volumes[*id as usize] = emitter_info.volume;
                            e_maxs[*id as usize] = emitter_info.attenuation_max;
                        }
                    }

                    if sorted_emitter_priority_levels.len() == 0 {
                        sorted_emitter_priority_levels.push(254);
                    }

                    for priority_level in sorted_emitter_priority_levels.iter().enumerate() {
                        let mut temp_vec_ids: Vec<usize> = Default::default();
                        let mut temp_vec_weights: Vec<f32> = Default::default();
                        for x in 0..MAX_EMITTERS {
                            // If playing and is a valid Id
                            if e_ids[x] < 0 || e_playing[x] == false{
                                continue;
                            }

                            // Push the weight + Id of emitters into temporary vecs
                            // Ordered biggest to smallest
                            if (reorder_priority_levels < total_emitters && priority_level.0 == 0) || e_priorities[x] == *priority_level.1 {
                                // weight = ditsance to listener * relative loudness of the audio samples * emitter volume
                                let weight = ((e_maxs[x] - (e_positions[x]).distance(listener_position)).max(0.1) / e_maxs[x])
                                        * raw_sample_volumes[e_ids[x] as usize].max(0.5) 
                                        * e_volumes[x];
                                if temp_vec_ids.len() == 0 {
                                    temp_vec_ids.push(e_ids[x] as usize);
                                    temp_vec_weights.push(weight);
                                }
                                else {
                                    let mut insert_where = 9999;
                                    for w in temp_vec_weights.iter().enumerate() {
                                        if *w.1 < weight {
                                            insert_where = w.0;
                                            break;
                                        }
                                    }
                                    if insert_where == 9999 {
                                        temp_vec_ids.push(e_ids[x] as usize);
                                        temp_vec_weights.push(weight);
                                    }
                                    else {
                                        temp_vec_ids.insert(insert_where, e_ids[x] as usize);
                                        temp_vec_weights.insert(insert_where, weight);
                                    }
                                }
                            }
                        }
                        prioritized_emitters.append(&mut temp_vec_ids);
                        if reorder_priority_levels < total_emitters {
                            break;
                        }
                    }
                    

                    // Setting the rank
                    for x in 0..emitter_current_priority_rank.len() {
                        // If emitter is playing
                        if emitter_current_priority_rank[x] < 9999 {
                            // index in 'prioritized_emitters' is equal to the rank
                            for y in 0..prioritized_emitters.len() {
                                if prioritized_emitters[y] == x {
                                    emitter_current_priority_rank[x] += y;
                                    break;
                                }
                            }
                        }
                    }

                    // Reset countdown
                    reorder_prioritized_emitters_countdown = 44100;
                }
            }
            else {
                reorder_prioritized_emitters_countdown -= 1;
            }

            // If the rank of an emitter is too big to play, we can still update the play position of the emitter.
            // We go through all the emitters one by one and 'current_non_real_voice_emitter' represents that emitter.
            current_non_real_voice_emitter += 0.5;
            if current_non_real_voice_emitter as i32 >= (total_emitters as i32 - MAX_REAL_VOICES as i32).max(0) {
                current_non_real_voice_emitter = 0.0;
            }

            // Track how many times we decode audio in this loop
            let mut extra_decode_operations = 0;

            // Only need to be [f32; audio_bus_map.len()], so BUFFER_SIZE should be way bigger
            let mut sample_values_sum =  [0.0; BUFFER_SIZE]; //Left Right
            let mut sample_values_1_sum = [0.0; BUFFER_SIZE]; //Center Subwoofer
            let mut sample_values_2_sum = [0.0; BUFFER_SIZE]; //Rear Left and Right
            let mut sample_values_3_sum = [0.0; BUFFER_SIZE]; //Surround Left and Right

            for (
                id,
                emitter_info,
                emitter_pos,
                emitter_last_pos,
                emitter_doppler,
                emitter_progress,
                emitter_decoded_progress,
                emitter_left,
                emitter_right,
                emitter_center,
                emitter_subwoofer,
                emitter_back_left,
                emitter_back_right,
                emitter_side_left,
                emitter_side_right,
                emitter_previous_mono_result,
                emitter_delayed_samples,
                emitter_end_of_audio
            ) in audio_emitters_map.iter_mut() {

                // id not assigned / no emitter
                if *id < 0 {
                    continue;
                }

                // Used to set correct play position on 'current_non_real_voice_emitter'
                let mut non_real_voice_speed_up = 1.0;

                // Get 'is_playing' and 'play_position' of the current emitter
                if emitter_feedback_sender.is_empty() {
                    if let Some(status) = feedback_statuses.get_mut(*id as usize) {
                        if status.0 == false {
                            status.0 = true;
                            feedback_statuses_updated += 1;
                        }
                        status.1 = emitter_info.is_playing;
                        status.2 = emitter_info.play_position;
                    }
                }

                // Don't play emitters that are low priority for performance
                // We still advance play positio of current_non_real_voice_emitter
                if let Some(rank) = emitter_current_priority_rank.get(*id as usize) {
                    if *rank >= MAX_REAL_VOICES {
                        if *rank == f64::floor(current_non_real_voice_emitter) as usize
                        && emitter_info.realtime_decoding == false {
                            non_real_voice_speed_up = (total_emitters as i32 - MAX_REAL_VOICES as i32).max(1) as f64;
                        }
                        else if *rank == f64::floor(current_non_real_voice_emitter) as usize
                        && emitter_info.realtime_decoding == true {
                            if let Some(res_id) = emitter_info.res_id {
                                if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                    if let Some(decoder_data) = all_audio_decoders.get(*decoder_data_index) {
                                        let to_44100: f64 = decoder_data.rate as f64 / 44100.0;
                                        non_real_voice_speed_up = (total_emitters as i32 - MAX_REAL_VOICES as i32).max(1) as f64;
                                        *emitter_progress += emitter_info.progress_per_frame.max(0.0) as f64 * to_44100 * non_real_voice_speed_up;
                                    
                                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                                            *val = 50;
                                        }
                                        if let Some(val) = play_new_position.get_mut(*id as usize) {
                                            *val = *emitter_progress / decoder_data.rate as f64;
                                        }
                                    }
                                }
                            }
                            continue;
                        }
                        else {
                          continue;
                        }
                    }
                }

                // check if 'is_playing' was toggled, 0 to 50 : fade volume in or out.
                let mut play_toggle: u16 = 0;
                if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                    play_toggle = *playing_toggle_value;
                }

                // Even when not playing, we let buffers drain before the emitter has fully stopped, 
                // assuming delay buffers are used in audio effects.
                let mut buffers_not_drained = false;
                if emitter_info.is_playing == false && play_toggle == 0{
                    if let Some(delay_buffer_vec) = all_delay_buffers.get_mut(*id as usize) {
                        for delay_buffer in delay_buffer_vec {
                            if delay_buffer.len() > 0 {
                                buffers_not_drained = true;
                                break;
                            }
                        }
                    }
                    if let Some(reverb_buffer_vec) = all_reverb_buffers.get_mut(*id as usize) {
                        for reverb_buffer in reverb_buffer_vec {
                            if reverb_buffer.len() > 0 {
                                // Check 10 samples to see if the reverb has stopped
                                for x in 0..10 {
                                    if reverb_buffer[x * 111] > 0.0000000001 || reverb_buffer[x * 111] < -0.0000000001 {
                                        buffers_not_drained = true;
                                        break;
                                    }
                                }
                            }
                            if buffers_not_drained {
                                break;
                            }
                        }
                    }
                }

                if (emitter_info.is_playing || play_toggle > 0) || buffers_not_drained {
                    // If the emitter has an audio resource
                    if let Some(res_id) = emitter_info.res_id {
                        // Get basic data about the audio resource
                        let mut channels : u8 = 0;
                        let mut rate : u32 = 0;
                        let mut sample_length : usize = 0;
                        let mut no_data = true;
                        if emitter_info.realtime_decoding == false {
                            if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                                if sample_data.0.len() > 0 {
                                    channels = sample_data.1;
                                    rate = sample_data.2;
                                    sample_length = sample_data.0.len();
                                    no_data = false;
                                }
                            }
                        }
                        else {
                            if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                if let Some(decoder_data) = all_audio_decoders.get(*decoder_data_index) {
                                    channels = decoder_data.channels;
                                    rate = decoder_data.rate;
                                    no_data = false;
                                }
                            }
                        }
                        
                        // Stop playing if no data found on the audio resource
                        if no_data && clearing_loops == 0{
                            emitter_info.is_playing = false;
                            emitter_info.play_position = 0.0;
                            continue;
                        }

                        // check if 'play_position' was changed
                        // 0 -> 50 : fade out volume
                        // 50 : change play_position
                        // 50 -> 100 : fade in volume
                        let mut play_pos_change = 0;
                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                            play_pos_change = *val;
                            if *val > 0 {
                                *val += 1;
                            }
                        }

                        // Audio has faded out and now we actually change the 'play_position'
                        let mut pre_changed_emitter_progress = 0.0;
                        if play_pos_change == 50 {
                            pre_changed_emitter_progress = *emitter_progress;
                            if let Some(val) = play_new_position.get_mut(*id as usize) {

                                (*emitter_progress) = val.max(0.0) as f64 * rate as f64;

                                if emitter_info.realtime_decoding {
                                    if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                        if let Some(decoder_data) = all_audio_decoders.get(*decoder_data_index) {
                                            if *emitter_progress > decoder_data.sample_count as f64 ||
                                            (*emitter_progress > emitter_info.end_position as f64 * decoder_data.rate as f64 && emitter_info.end_position > 0.0){
                                                if emitter_info.loopable {
                                                    let start = emitter_info.loop_position as f64 * rate as f64;
                                                    let mut end_trim = 0.0;
                                                    if emitter_info.end_position > 0.0 {
                                                        end_trim = (decoder_data.sample_count - (emitter_info.end_position * rate as f32) as u32) as f64;
                                                    }
                                                    let extra = (*emitter_progress) - (decoder_data.sample_count as f64 - end_trim);
                                                    let possible_new_pos_window_size = decoder_data.sample_count as f64 - start - end_trim;
                                                    (*emitter_progress) = extra % possible_new_pos_window_size + start;
                                                    *val = (*emitter_progress) / rate as f64;
                                                } else {
                                                    emitter_info.is_playing = false;
                                                    if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                                        *playing_toggle_value = 0;
                                                    }
                                                    emitter_info.play_position = 0.0;
                                                    *emitter_end_of_audio = false;
                                                    continue;
                                                }
                                            }
                                        }
                                    }
                                }
                                else {
                                    if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                                        if sample_data.0.len() > 0 {
                                            if *emitter_progress > sample_data.0.len() as f64 ||
                                            (*emitter_progress > emitter_info.end_position as f64 * rate as f64 && emitter_info.end_position > 0.0){
                                                if emitter_info.loopable {
                                                    let start = emitter_info.loop_position as f64 * rate as f64;
                                                    let mut end_trim = 0.0;
                                                    if emitter_info.end_position > 0.0 {
                                                        end_trim = (sample_data.0.len() - (emitter_info.end_position * rate as f32) as usize) as f64
                                                    }
                                                    let extra = (*emitter_progress) - (sample_data.0.len() as f64 - end_trim);
                                                    let possible_new_pos_window_size = sample_data.0.len() as f64 - start - end_trim;
                                                    (*emitter_progress) = extra % possible_new_pos_window_size + start;
                                                    *val = (*emitter_progress) / rate as f64;
                                                    } else {
                                                        emitter_info.is_playing = false;
                                                        if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                                            *playing_toggle_value = 0;
                                                        }
                                                        emitter_info.play_position = 0.0;
                                                        *emitter_end_of_audio = false;
                                                        continue;
                                                    }
                                            }
                                        }
                                    }
                                }
                            }
                            *emitter_decoded_progress = (*emitter_progress).floor() * channels as f64;
                        }


                        // In the beginning, emitter_decoded_progress is set to 0.
                        // We need to set the audio decoder to the right position if we start playing
                        // at some position after the beginning.
                        if (*emitter_progress) > 64.0 && *emitter_decoded_progress == 0.0 && emitter_info.realtime_decoding {

                            *emitter_decoded_progress = (*emitter_progress).floor() * channels as f64;

                            if emitter_info.is_playing || play_toggle > 0 {
                                
                                let new_position = (*emitter_progress) / rate as f64;
                                let fraction = new_position - new_position.floor();

                                //let mut current_decoder = all_audio_decoders.get_mut(&res_id).unwrap();
                                let mut decoder_index = 0;
                                if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                    decoder_index = *decoder_data_index;
                                }
                                let current_decoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                let _ = current_decoder.format.seek(symphonia::core::formats::SeekMode::Coarse,
                                    symphonia::core::formats::SeekTo::Time 
                                    { time: Time::new(new_position as u64, fraction as f64), //(1000000000.0 * nano_seconds as f64)), 
                                        track_id: Some(current_decoder.track)});
                                current_decoder.decoder.reset();
                            }
                        }

                        let sampling_offset: f64 = *emitter_progress;
                        //let decoded_samples: Vec<f32> = Default::default();
                        let mut decoded_samples_length = 0;

                        if emitter_info.realtime_decoding {
                            
                            if let Some(current_decoded_samples) = all_current_decoded_audio_samples.get_mut(res_id as usize) {

                                if play_pos_change == 50 {
                                    let mut new_position = 0.0;
                                    if let Some(val) = play_new_position.get_mut(*id as usize) {
                                        new_position = *val;
                                    }
                                    let fraction = new_position - new_position.floor();

                                    if new_position <= 0.0 {
                                        let mut decoder_index = 0;
                                        if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                            decoder_index = *decoder_data_index;
                                        }
                                        let current_decoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                        let _ = current_decoder.format.seek(symphonia::core::formats::SeekMode::Coarse,
                                            symphonia::core::formats::SeekTo::Time 
                                            { time: Time::new(0, 0.0), 
                                                track_id: Some(current_decoder.track)});
                                        current_decoder.decoder.reset();
                                        *emitter_decoded_progress = 0.0;
                                    }
                                    else {
                                        // Reset decoder
                                        let mut decoder_index = 0;
                                        if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                            decoder_index = *decoder_data_index;
                                        }
                                        let current_decoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                        let _ = current_decoder.format.seek(symphonia::core::formats::SeekMode::Coarse,
                                            symphonia::core::formats::SeekTo::Time 
                                            { time: Time::new(new_position as u64, fraction as f64), //(1000000000.0 * nano_seconds as f64)), 
                                                track_id: Some(current_decoder.track)});
                                        current_decoder.decoder.reset();
                                    }

                                    if pre_changed_emitter_progress.floor() * 2.0 + 4.0 < current_decoded_samples.len() as f64 {
                                        current_decoded_samples.drain(
                                        (pre_changed_emitter_progress.floor() * 2.0 + 4.0) as usize..current_decoded_samples.len());
                                    }
                                }

                                if emitter_channel == 0 as u8 && (emitter_info.is_playing || play_toggle > 0) { // && channels == 1) || channels == 2 {
                                    // See if we need to decode samples
                                    if current_decoded_samples.len() <= 0 || 
                                        //(sampling_offset - sampling_offset.floor()) as usize * 2 + 3
                                        (sampling_offset * channels as f64 + 10.0 - (*emitter_decoded_progress))
                                         >= current_decoded_samples.len() as f64  ||

                                        (extra_decode_operations == 0 &&
                                        current_decoded_samples.len() < 256 && (*emitter_end_of_audio) == false)
                                        {

                                        if current_decoded_samples.len() > 0 &&
                                        (sampling_offset * channels as f64 + 10.0 - (*emitter_decoded_progress))
                                        < current_decoded_samples.len() as f64 {
                                            extra_decode_operations += 1;
                                        }

                                        let mut decoder_index = 0;
                                        if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                            decoder_index = *decoder_data_index;
                                        }
                                        let current_decoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                        let mut my_vec: Vec<f32>;
                                        (my_vec, *emitter_end_of_audio) = decode_audio(current_decoder);
                                        current_decoded_samples.append(&mut my_vec);

                                        if *emitter_progress > emitter_info.end_position as f64 * current_decoder.rate as f64 && emitter_info.end_position > 0.0{
                                            *emitter_end_of_audio = true;
                                        }
                                    }

                                    if (sampling_offset * channels as f64 - (*emitter_decoded_progress)) > 64.0 {
                                        current_decoded_samples.drain(0..32);
                                        *emitter_decoded_progress += 32.0;
                                    }

                                }
                                //decoded_samples = current_decoded_samples.clone();
                                decoded_samples_length = current_decoded_samples.len();
                            }
                        }

                        // The Audio has faded in after changing the play_position and we reset 'play_position_changed[id]'
                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                            if play_pos_change >= 100 {
                              *val = 0;
                            }
                        }

                        // Do we process both left and right channels of an audio file?
                        // Also, at a distance, we can choose to only process one of those channels.
                        let mut stereo_processing = emitter_info.process_stereo;
                        if (*emitter_pos).distance(listener_position) > emitter_info.process_stereo_distance 
                        && emitter_info.process_stereo_distance > 0.0 {
                            stereo_processing = false;
                        }

                        
                        //let index_even_odd = (*emitter_progress).floor() as usize;
                        let index = sampling_offset.floor() as usize;
                        let mut index_lerp = sampling_offset - sampling_offset.floor();
                        let mut sample_floor: usize = 0;
                        let mut sample_ceil: usize = 0;
                        let mut result: f32 = 0.0;
                        
                        // Get the audio sample before and after the current play position and how far it is from
                        // from the sample before.
                        if stereo_processing || emitter_channel == 0 {

                            let mut play_position_change_progress = 0;
                            if let Some(val) = play_position_changed.get_mut(*id as usize) {
                                play_position_change_progress = *val;
                            }

                            // End of audio file and using predecoded audio samples.
                            let indexable_samples = sample_length * 2 ;// * (3 - channels) as usize;
                            let indexable_samples_with_end_position = (emitter_info.end_position * 2.0 * rate as f32) as usize;//  * channels as usize;
                            if (index * 2 + 3 >= indexable_samples || (index * 2 + 3 >= indexable_samples_with_end_position && emitter_info.end_position > 0.0))
                             && emitter_info.realtime_decoding == false && (emitter_info.is_playing || play_toggle > 0){
                                if emitter_info.loopable { // Loops
                                    if channels == 1 {
                                        sample_floor = 0;
                                        sample_ceil = 1;
                                    }
                                    else {
                                        sample_floor = 0;
                                        sample_ceil = 1;//2;
                                    }
                                    *emitter_progress = 0.0;
                                    if emitter_info.loop_position > 0.0 {
                                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                                            *val = 50;
                                        }
                                    }
                                }
                                else {
                                    if play_position_change_progress > 0 {
                                        continue;
                                    }
                                    emitter_info.is_playing = false;
                                    if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                        *playing_toggle_value = 0;
                                    }
                                    emitter_info.play_position = 0.0;
                                    *emitter_end_of_audio = false;
                                    continue; //return Some(0.0);
                                }
                            }
                            else if // End of audio file and decoding audio
                            emitter_info.realtime_decoding && (*emitter_end_of_audio) && (emitter_info.is_playing || play_toggle > 0) {
                                if emitter_info.loopable { // Loops

                                    if emitter_info.loop_position > 0.0 {
                                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                                            *val = 50;
                                        }
                                        if let Some(val) = play_new_position.get_mut(*id as usize) {
                                            *val = emitter_info.loop_position as f64;
                                        }
                                        *emitter_end_of_audio = false;
                                        continue;
                                    } 
                                    else {

                                        // Reset decoder
                                        let mut decoder_index = 0;
                                        if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                            decoder_index = *decoder_data_index;
                                        }
                                        let current_decoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                        let _ = current_decoder.format.seek(symphonia::core::formats::SeekMode::Coarse,
                                            symphonia::core::formats::SeekTo::TimeStamp { ts: 0, track_id: current_decoder.track});
                                        current_decoder.decoder.reset();

                                        // Get samples from the beginning
                                        let mut my_vec: Vec<f32>;
                                        (my_vec, *emitter_end_of_audio) = decode_audio( current_decoder);
                                        
                                        if let Some(current_decoded_samples) = all_current_decoded_audio_samples.get_mut(res_id as usize) {
                                            decoded_samples_length = my_vec.len();
                                            current_decoded_samples.clear();
                                            current_decoded_samples.append(&mut my_vec);
                                        }

                                        // If there is an error when looping
                                        if decoded_samples_length == 0 {
                                            emitter_info.is_playing = false;
                                            if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                                *playing_toggle_value = 0;
                                            }
                                            emitter_info.play_position = 0.0;
                                            *emitter_end_of_audio = false;
                                            continue; //return Some(0.0);
                                        } 
                                        else {
                                            if channels == 1 {
                                                sample_floor = 0;
                                                sample_ceil = 1;
                                            }
                                            else {
                                                sample_floor = 0;
                                                sample_ceil = 1;//2;
                                            }
                                            if decoded_samples_length == 1 {
                                                sample_ceil = 0;
                                            }
                                            *emitter_progress = 0.0;
                                            *emitter_decoded_progress = 0.0;
                                        }
                                    }
                                }
                                else {
                                    if play_position_change_progress > 0 {
                                        continue;
                                    }
                                    emitter_info.is_playing = false;
                                    if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                        *playing_toggle_value = 0;
                                    }
                                    emitter_info.play_position = 0.0;
                                    *emitter_progress = 0.0;
                                    *emitter_decoded_progress = 0.0;
                                    *emitter_end_of_audio = false;
                                    continue; //return Some(0.0);
                                }
                            }
                            else { // Get next samples because we havn't gotten to the end of the file
                                if channels == 1 {
                                    sample_floor = index;
                                    sample_ceil = index + 1;
                                }
                                else {
                                    if emitter_channel == 0 {
                                        sample_floor = index * 2 + 0;
                                        sample_ceil = index * 2 + 2;
                                    }
                                    else {
                                        sample_floor = index * 2 + 1;
                                        sample_ceil = index * 2 + 3;
                                    }
                                }
                            }
                        }

                        // Progress emitter play position. This is effected by doppler. We also convert speed to 44100hz.
                        if emitter_channel == 1 as u8 
                        //((emitter_channel == 1 && emitter_info.process_stereo) || (emitter_channel == 0 && emitter_info.process_stereo == false))
                        && (emitter_info.is_playing || play_toggle > 0) { // && channels == 1) || channels == 2 {

                            let doppler_time_effect: f64 = 343.0 / (343.0 - 
                                ((listener_last_position).distance(*emitter_last_pos) as f64 - 
                                ((listener_position).distance(*emitter_pos)) as f64) * emitter_info.doppler as f64
                            ).abs();

                            let current_doppler_time_effect: f64 = (*emitter_doppler).lerp(
                                doppler_time_effect as f64, 
                                (buffer_progress as f64) / (BUFFER_SIZE / 4) as f64);

                            if buffer_progress >= (BUFFER_SIZE / 4) - 1 {
                                *emitter_doppler = doppler_time_effect;
                            }

                            let to_44100: f64 = rate as f64 / 44100.0;
                            if emitter_info.realtime_decoding {
                                *emitter_progress += 
                                emitter_info.progress_per_frame.max(0.0) as f64 * 1.0 * current_doppler_time_effect * to_44100 * non_real_voice_speed_up;
                            }
                            else {
                                *emitter_progress += 
                                emitter_info.progress_per_frame.max(0.0) as f64 * 1.0 * current_doppler_time_effect * to_44100 * non_real_voice_speed_up;
                            }
                        }

                        // emitter_info.is_playing = false;
                        // Set play position and reset 
                        if emitter_channel == 1 as u8 && clearing_loops == 0
                        {
                            emitter_info.play_position = (*emitter_progress) as f32 / (rate as f32);
                            //if (emitter_info.is_playing == false && play_toggle == 0) && buffers_not_drained == false{
                            //    *emitter_end_of_audio = false;
                            //    continue;
                            //}
                        }

                        // Set 'index_lerp' based on SampleInterpolation
                        if (emitter_info.is_playing || play_toggle > 0)  && (stereo_processing || emitter_channel == 0) {

                            match emitter_info.sample_interpolation {
                                SampleInterpolation::Floor => {
                                    index_lerp = index_lerp.floor();
                                },
                                SampleInterpolation::Ceil => {
                                    index_lerp = index_lerp.ceil();
                                },
                                SampleInterpolation::Round => {
                                    index_lerp = index_lerp.round();
                                },
                                SampleInterpolation::Lerp => {},
                                SampleInterpolation::Slerp => {
                                    index_lerp = index_lerp * index_lerp * (3.0 - 2.0 * index_lerp);
                                },
                                SampleInterpolation::Cubic => {
                                    if emitter_info.realtime_decoding {
                                        if let Some(current_decoded_samples) = all_current_decoded_audio_samples.get_mut(res_id as usize) {
                                            if sample_floor >= channels as usize {
                                                let p0: f64 = current_decoded_samples[sample_floor - channels as usize] as f64;
                                                let p1: f64 = current_decoded_samples[sample_floor] as f64;
                                                let p2: f64 = current_decoded_samples[sample_ceil] as f64;
                                                let p3: f64 = current_decoded_samples[sample_floor + channels as usize] as f64;
                                                index_lerp =  index_lerp*(p2 - p0 + index_lerp*(2.0*p0 - 5.0*p1 + 4.0*p2 - p3 + index_lerp*(3.0*(p1 - p2) + p3 - p0)));
                                            }
                                            else {
                                                index_lerp = index_lerp * index_lerp * (3.0 - 2.0 * index_lerp);
                                            }
                                        }
                                    }
                                    else {
                                        if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                                            if sample_data.0.len() > 0 {
                                                if sample_floor >= channels as usize {
                                                    let p0: f64 = sample_data.0[sample_floor - channels as usize] as f64;
                                                    let p1: f64 = sample_data.0[sample_floor] as f64;
                                                    let p2: f64 = sample_data.0[sample_ceil] as f64;
                                                    let p3: f64 = sample_data.0[sample_floor + channels as usize] as f64;
                                                    index_lerp =  p1 + 0.5 * index_lerp*(p2 - p0 + index_lerp*(2.0*p0 - 5.0*p1 + 4.0*p2 - p3 + index_lerp*(3.0*(p1 - p2) + p3 - p0)));
                                                } else {
                                                    index_lerp = index_lerp * index_lerp * (3.0 - 2.0 * index_lerp);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                                
                            // Get 'result' based on the 'sample_floor' and 'sample_ceil' and 'index_lerp'
                            if emitter_info.realtime_decoding {

                                if decoded_samples_length == 0 {
                                    continue;
                                }
                                if DEBUG_PLAY_STATUS {
                                    if sample_floor as f64 - (*emitter_decoded_progress) < 0.0 || 
                                    sample_floor as f64 - (*emitter_decoded_progress) > decoded_samples_length as f64{
                                        println!("Error: Progrss: {:?} Decoded Progress: {:?}", *emitter_progress, *emitter_decoded_progress);
                                    }
                                }
                                sample_floor -= (*emitter_decoded_progress as usize).min(sample_floor);
                                sample_ceil -= (*emitter_decoded_progress as usize).min(sample_ceil);

                                if emitter_info.is_playing || play_toggle > 0 {
                                    if let Some(current_decoded_samples) = all_current_decoded_audio_samples.get_mut(res_id as usize) {
                                        if DEBUG_PLAY_STATUS {
                                            if sample_floor >= current_decoded_samples.len() || 
                                            sample_ceil >= current_decoded_samples.len() {
                                                println!("Error: ID: {:?}, Name: {:?}", id, emitter_info.res_name);
                                            }
                                        }
                                        let floor_val = current_decoded_samples[sample_floor];
                                        let ceil_val = current_decoded_samples[sample_ceil];

                                        result = floor_val.lerp(ceil_val, index_lerp as f32);
                                    }
                                }
                            }
                            else {
                                if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                                    if sample_data.0.len() > 0 {
                                        result = sample_data.0[sample_floor].lerp(sample_data.0[sample_ceil], index_lerp as f32);
                                    }
                                }
                            }
                        }

                        let pi = 3.14159265359;
                        let mut b0 = 0.0;
                        let mut b1 = 0.0;
                        let mut b2 = 0.0;
                        let mut a0 = 0.0;
                        let mut a1 = 0.0;
                        let mut a2 = 0.0;

                        let mut effect_index = 0;
                        let mut reverb_buffer_index = 0;
                        let mut fft_buffer_index = 0;
                        let mut delay_buffer_index = 0;
                        let mut oscillation_time_index = 0;

                        // All effect processing for effects on an individual emitter
                        if emitter_channel == 0 || stereo_processing {
                            for effect in &emitter_info.effects {
                                
                                if matches!(*effect, AudioEffect::Widen { .. }) ||
                                matches!(*effect, AudioEffect::Chorus { .. }) ||
                                matches!(*effect, AudioEffect::Delay { .. }) ||
                                matches!(*effect, AudioEffect::Reverb { .. }) ||
                                matches!(*effect, AudioEffect::PitchShifter { .. })
                                {
                                    if let Some(delay_buffer_vec) = all_delay_buffers.get_mut(*id as usize) {
                                        for delay_buffer in delay_buffer_vec {
                                            //Delay buffer has 2 second * x channels worth of data
                                            if delay_buffer.len() > (rate * 2 * channels as u32) as usize {
                                                delay_buffer.drain(0..88200);
                                            }
                                            //Add current sample to delay buffers
                                            if emitter_info.is_playing || play_toggle > 0{
                                                delay_buffer.push(result);
                                            }
                                            else {
                                                // Clear delay buffers after some time has passed when not playing
                                                let mut drained_buffer = false;
                                                if *emitter_delayed_samples >= delay_buffer.len()
                                                {
                                                    drained_buffer = true;
                                                }
                                                if drained_buffer {
                                                    delay_buffer.clear();
                                                }
                                                else {
                                                    delay_buffer.push(0.0);
                                                    *emitter_delayed_samples += 1;
                                                }
                                            }
                                        }
                                        
                                    }
                                }

                                match *effect {
                                    AudioEffect::LowPass { frequency_cutoff, q_factor } =>
                                    { //LPF
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = (1.0 - f32::cos(w0)) / 2.0;
                                        b1 = 1.0 - f32::cos(w0);
                                        b2 = (1.0 - f32::cos(w0)) / 2.0;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::HighPass { frequency_cutoff, q_factor } =>
                                    { //HPR
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = (1.0 + f32::cos(w0)) / 2.0;
                                        b1 = -(1.0 + f32::cos(w0));
                                        b2 = (1.0 + f32::cos(w0)) / 2.0;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::BandPass { center_frequency, band_width } =>
                                    { //BPF
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));

                                        b0 = alpha_bw;
                                        b1 = 0.0;
                                        b2 = -alpha_bw;
                                        a0 = 1.0 + alpha_bw;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw;
                                    },
                                    AudioEffect::Notch { center_frequency, band_width } =>
                                    { //Notch
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));
                                        
                                        b0 = 1.0;
                                        b1 = -2.0 * f32::cos(center_w0);
                                        b2 = 1.0;
                                        a0 = 1.0 + alpha_bw;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw;
                                    },
                                    AudioEffect::AllPass { frequency_cutoff, q_factor} => 
                                    { //APF
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = 1.0 - alpha;
                                        b1 = -2.0 * f32::cos(w0);
                                        b2 = 1.0 + alpha;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::PeakingEQ { center_frequency, band_width, db_gain } =>
                                    { //PeakingEQ
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));

                                        b0 = 1.0 + alpha_bw * amp;
                                        b1 = -2.0 * f32::cos(center_w0);
                                        b2 = 1.0 - alpha_bw * amp;
                                        a0 = 1.0 + alpha_bw / amp;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw / amp;
                                    },
                                    AudioEffect::LowShelf { shelving_mid_frequency, slope, db_gain } =>
                                    { //LowShelf
                                        let w0 = 2.0*pi*shelving_mid_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_s = f32::sin(w0)/2.0 * f32::sqrt((amp + 1.0/amp)*(1.0/slope - 1.0) + 2.0);

                                        b0 = amp * ((amp+1.0) - (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s);
                                        b1 = 2.0 * amp * ((amp-1.0) - (amp+1.0) * f32::cos(w0));
                                        b2 = amp * ((amp+1.0) - (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s);
                                        a0 = (amp+1.0) + (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s;
                                        a1 = -2.0 * ((amp-1.0) + (amp+1.0)*f32::cos(w0));
                                        a2 = (amp+1.0) + (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s;
                                    },
                                    AudioEffect::HighShelf { shelving_mid_frequency, slope, db_gain } =>
                                    { //HighShelf
                                        let w0 = 2.0*pi*shelving_mid_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_s = f32::sin(w0)/2.0 * f32::sqrt((amp + 1.0/amp)*(1.0/slope - 1.0) + 2.0);

                                        b0 = amp * ((amp+1.0) + (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s);
                                        b1 = -2.0 * amp * ((amp-1.0) + (amp+1.0) * f32::cos(w0));
                                        b2 = amp * ((amp+1.0) + (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s);
                                        a0 = (amp+1.0) - (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s;
                                        a1 = 2.0 * ((amp-1.0) - (amp+1.0) * f32::cos(w0));
                                        a2 = (amp+1.0) - (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s;
                                    },
                                    AudioEffect::Widen {multiplier} =>
                                    {
                                        // Haas Effect
                                        if let Some(delay_buffer) = all_delay_buffers.get_mut(*id as usize) {
                                            if emitter_channel == 0 {
                                                if((delay_buffer[delay_buffer_index].len() - 1) as i32) - (132.2 * multiplier) as i32 > 0 {
                                                    result = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (132.2 * multiplier) as usize];
                                                }
                                            }
                                        }
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Chorus { delay, input_volume, voice_count, oscillation_speed } =>
                                    {
                                        if let Some(oscillation_times) = all_oscillation_times.get_mut(*id as usize) {
                                            if let Some(delay_buffer) = all_delay_buffers.get_mut(*id as usize) {
                                                let spacing = delay; //32768.0;
                                                result *= input_volume;

                                                for i in 0..voice_count{
                                                    oscillation_times[oscillation_time_index] += oscillation_speed;//0.000001;
                                                    //let accumulation_distance = 32768 / powf(1.05, i as f32) as usize;
                                                    //accumulate += accumulation_distance;
                                                    if((delay_buffer[delay_buffer_index].len() as i32 - 1)) - (i as i32  * spacing) > 0 {

                                                        let mut gap = i as f32 * (spacing as f32 / 2.0 + (spacing as f32 / 2.0) * f32::sin(oscillation_times[oscillation_time_index] + i as f32));
                                                        if (emitter_channel == 1 && gap % 2.0 != 0.0) || (emitter_channel == 0 && gap % 2.0 == 0.0) {
                                                            gap -= 1.0;
                                                        }
                                                        result += delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - gap as usize] * 0.6;
                                                    }
                                                }
                                            }
                                        }
                                        oscillation_time_index += 1;
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Delay { delay, input_volume, voice_count} =>
                                    {
                                        if let Some(delay_buffer) = all_delay_buffers.get_mut(*id as usize) {
                                            let mut accumulate = 0;
                                            result *= input_volume;

                                            for i in 0..voice_count{
                                                //let accumulation_distance = 32768 / powf(1.05, i as f32) as usize;
                                                let accumulation_distance = (delay as usize) / powf(1.05, i as f32) as usize;
                                                accumulate += accumulation_distance;
                                                if((delay_buffer[delay_buffer_index].len() as i32 - 1)) - (accumulate as i32) > 0 {
                                                    result += delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - accumulate] 
                                                    / ((((i as f32) / 1.05) + 1.0) * 2.0);
                                                    
                                                }
                                            }
                                            let _ = result.clamp(-input_volume, input_volume);
                                        }
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Distortion { multiplier, distortion_cap } =>
                                    {
                                        result *= multiplier;
                                        result = result.clamp(-1.0 * distortion_cap, distortion_cap);
                                    },
                                    AudioEffect::PitchShifter { semitones } =>
                                    {
                                        let window_size = 4096;
                                        if let Some(fft_buffer) = all_fft_buffers.get_mut(*id as usize) {
                                            if let Some(delay_buffer) = all_delay_buffers.get_mut(*id as usize) {
                                                if let Some(oscillation_times) = all_oscillation_times.get_mut(*id as usize) {
                                                    if delay_buffer[delay_buffer_index].len() == window_size 
                                                    || oscillation_times[oscillation_time_index] == window_size as f32 /4.0
                                                    || oscillation_times[oscillation_time_index] == window_size as f32 {

                                                        let mut real_planner = RealFftPlanner::<f32>::new();
                                                        let r2c = real_planner.plan_fft_forward(window_size/2);
                                                        let r2c2 = real_planner.plan_fft_forward(window_size/2);
                                                        let indata = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - window_size)..].to_vec();
                                                        let mut spectrum = r2c.make_output_vec();
                                                        let mut spectrum2 = r2c.make_output_vec();
                                                        let semitones_in_an_octave = 12.0;

                                                        let mut indata0 : Vec<f32> = Default::default();
                                                        let mut indata1 : Vec<f32> = Default::default();
                                                        for x in 0..window_size {
                                                            if x % 2 == 0 {
                                                                indata0.push(indata[x]);
                                                            } else {
                                                                indata1.push(indata[x]);
                                                            }
                                                        }

                                                        for x in 0..window_size/2 {
                                                            indata0[x] /= 1024.0;
                                                            indata1[x] /= 1024.0;
                                                            indata0[x] *= 0.5 - 0.5 * f32::cos( (2.0 * pi * x as f32) / ((window_size as f32/2.0) - 1.0));
                                                            indata1[x] *= 0.5 - 0.5 * f32::cos( (2.0 * pi * x as f32) / ((window_size as f32/2.0) - 1.0));
                                                        }
                                                        r2c.process(&mut indata0, &mut spectrum).unwrap();
                                                        r2c2.process(&mut indata1, &mut spectrum2).unwrap();

                                                        let c2r = real_planner.plan_fft_inverse(window_size/2);
                                                        let c2r2 = real_planner.plan_fft_inverse(window_size/2);
                                                        let mut outdata1 = c2r.make_output_vec();
                                                        let mut outdata2 = c2r2.make_output_vec();

                                                        for ch in 0..2 {
                                                            let scaling = f32::powf(2.0, (semitones * -1.0) / semitones_in_an_octave);

                                                            if scaling < 1.0 {
                                                                for x in (0..(window_size/4 + 1)).rev() {
                                                                    let new_sample = x as f32 * scaling;
                                                                    let new_sample_floor = new_sample.floor();
                                                                    let new_sample_ceil = new_sample.ceil();
                                                                    let new_sample_lerp = new_sample - new_sample_floor;
                                                                    if ch == 0 {
                                                                        spectrum[x] = Complex{
                                                                            re: f32::lerp(spectrum[new_sample_floor as usize].re, spectrum[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum[new_sample_floor as usize].im, spectrum[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    else {
                                                                        spectrum2[x] = Complex{
                                                                            re: f32::lerp(spectrum2[new_sample_floor as usize].re, spectrum2[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum2[new_sample_floor as usize].im, spectrum2[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                }
                                                            }
                                                            else {
                                                                for x in 0..(window_size/4 + 1) {
                                                                    let new_sample = x as f32 * scaling;
                                                                    let new_sample_floor = new_sample.floor();
                                                                    let new_sample_ceil = new_sample.ceil();
                                                                    let new_sample_lerp = new_sample - new_sample_floor;
                                                                    if new_sample_ceil > (window_size as f32 / 4.0) {
                                                                        break;
                                                                    }
                                                                    if ch == 0 {
                                                                        spectrum[x] = Complex{
                                                                            re: f32::lerp(spectrum[new_sample_floor as usize].re, spectrum[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum[new_sample_floor as usize].im, spectrum[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    else {
                                                                        spectrum2[x] = Complex{
                                                                            re: f32::lerp(spectrum2[new_sample_floor as usize].re, spectrum2[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum2[new_sample_floor as usize].im, spectrum2[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                }
                                                            }
                                                            if ch == 0 {
                                                                spectrum[window_size/4] = Complex {re: 0.0, im: 0.0};
                                                            }
                                                            else {
                                                                spectrum2[window_size/4] = Complex {re: 0.0, im: 0.0};
                                                            }

                                                            // inverse transform the spectrum back to a real-valued signal
                                                            if ch == 0 {
                                                                c2r.process(&mut spectrum, &mut outdata1).unwrap();
                                                            } 
                                                            else {
                                                                c2r2.process(&mut spectrum2, &mut outdata2).unwrap();
                                                            }
                                                        }

                                                        let mut outdata: Vec<f32> = Default::default();
                                                        for index in 0..(window_size/2) {
                                                            outdata.push(outdata1[index] * (0.5 - 0.5 * f32::cos( (2.0 * pi * index as f32) / ((window_size as f32/2.0) - 1.0))) );
                                                            outdata.push(outdata2[index] * (0.5 - 0.5 * f32::cos( (2.0 * pi * index as f32) / ((window_size as f32/2.0) - 1.0))) );
                                                        }

                                                        // Old code where we offset fft window by 1/2 the window size
                                                        /*if fft_buffer[fft_buffer_index * 2].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 2].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 2][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 2].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 2 + 1].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 2].drain(0..(window_size/2));
                                                            fft_buffer[fft_buffer_index * 2 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 2][0];
                                                            //oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 2].len() == window_size/2 &&
                                                                fft_buffer[fft_buffer_index * 2 + 1].len() == window_size {
                                                            fft_buffer[fft_buffer_index * 2].drain(0..(window_size/2));
                                                            fft_buffer[fft_buffer_index * 2 + 1].drain(0..(window_size/2));
                                                            fft_buffer[fft_buffer_index * 2].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 2 + 1][0];
                                                            //oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 2].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 2 + 1].len() == window_size/2 {
                                                            fft_buffer[fft_buffer_index * 2].drain(0..(window_size/2));
                                                            fft_buffer[fft_buffer_index * 2 + 1].drain(0..(window_size/2));
                                                            fft_buffer[fft_buffer_index * 2 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 2][0];
                                                            //oscillation_times[oscillation_time_index] = 0.0;
                                                        }*/

                                                        // Current code where we offset fft window by a 1/4 the window size
                                                        if fft_buffer[fft_buffer_index * 4].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 4].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 1][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 2][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == window_size / 2 &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 3].len() == 0 {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 3][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == window_size / 4 &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == window_size / 2 &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_buffer_index * 4 + 3].len() == window_size {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == window_size / 4 &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == window_size / 2 &&
                                                                fft_buffer[fft_buffer_index * 4 + 3].len() == (window_size / 4) * 3  {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 1][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == (window_size / 4) * 3  &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == window_size / 4 &&
                                                                fft_buffer[fft_buffer_index * 4 + 3].len() == window_size / 2  {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 2][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_buffer_index * 4].len() == window_size / 2  &&
                                                                fft_buffer[fft_buffer_index * 4 + 1].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_buffer_index * 4 + 2].len() == window_size &&
                                                                fft_buffer[fft_buffer_index * 4 + 3].len() == window_size / 4  {
                                                            fft_buffer[fft_buffer_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_buffer_index * 4 + 3].append(&mut outdata);
                                                            result = fft_buffer[fft_buffer_index * 4 + 3][0];
                                                            oscillation_times[oscillation_time_index] = 0.0;
                                                        }

                                                    }

                                                    if let Some(oscillation_times) = all_oscillation_times.get_mut(*id as usize) {
                                                        result = 0.0;
                                                        if fft_buffer[fft_buffer_index * 4].len() > 0 {
                                                            result += fft_buffer[fft_buffer_index * 4][oscillation_times[oscillation_time_index] as usize];
                                                        }
                                                        if fft_buffer[fft_buffer_index * 4 + 1].len() > 0 {
                                                            result += fft_buffer[fft_buffer_index * 4 + 1][oscillation_times[oscillation_time_index] as usize];
                                                        }
                                                        if fft_buffer[fft_buffer_index * 4 + 2].len() > 0 {
                                                            result += fft_buffer[fft_buffer_index * 4 + 2][oscillation_times[oscillation_time_index] as usize];
                                                        }
                                                        if fft_buffer[fft_buffer_index * 4 + 3].len() > 0 {
                                                            result += fft_buffer[fft_buffer_index * 4 + 3][oscillation_times[oscillation_time_index] as usize];
                                                        }
                                                        if fft_buffer[fft_buffer_index * 4].len() > 0 || 
                                                            fft_buffer[fft_buffer_index * 4 + 1].len() > 0 ||
                                                            fft_buffer[fft_buffer_index * 4 + 2].len() > 0 ||
                                                            fft_buffer[fft_buffer_index * 4 + 3].len() > 0 {
                                                            oscillation_times[oscillation_time_index] += 1.0;
                                                        }
                                                    }                                               
                                                }
                                            }
                                        }
                                        delay_buffer_index += 1;
                                        oscillation_time_index += 1;
                                        fft_buffer_index += 1;
                                    },
                                    AudioEffect::Reverb { fade, comb_filter_feedback, all_pass_feedback, wet, dry} =>
                                    {
                                        let original_result = result;
                                        let reverb_index = reverb_buffer_index * 2 + (emitter_channel as usize % 2);
                                        if let Some(reverb_buffer) = all_reverb_buffers.get_mut(*id as usize){

                                            if reverb_buffer[reverb_index].len() == 0 {
                                                // reverb_buffer[reverb_index] = [[A 0..39999][B 40000...59999][C 60000...60007][D 60008...60015][E 60016...60020]]
                                                // A = comb-filter buffers
                                                // B = all-pass buffers
                                                // C = comb-filter buffer progresses
                                                // D = comb-filter filter stores
                                                // E = all-pass buffer progresses
                                                reverb_buffer[reverb_index].resize(5000 * 12 + 8 + 8 + 4, 0.0);
                                            }

                                            result /= 8.0;
                                            for next_index in 0..8 {

                                                let comb: usize;
                                                comb = match next_index {
                                                    0 => 1116,
                                                    1 => 1188,
                                                    2 => 1277,
                                                    3 => 1356,
                                                    4 => 1422,
                                                    5 => 1491,
                                                    6 => 1557,
                                                    7 => 1617,
                                                    _ => 1111,
                                                };

                                                let start_index = next_index * 5000;
                                                let progress_index = 60000 + next_index;
                                                let progress = reverb_buffer[reverb_index][progress_index] as usize;
                                                let filter_store = 60008 + next_index;
                                                let output = reverb_buffer[reverb_index][start_index + progress];

                                                let faded = output * (1.0-fade);

                                                reverb_buffer[reverb_index][filter_store] = 
                                                faded + reverb_buffer[reverb_index][start_index + progress] * fade;

                                                reverb_buffer[reverb_index][start_index + progress] = 
                                                result + reverb_buffer[reverb_index][filter_store] * comb_filter_feedback;

                                                reverb_buffer[reverb_index][progress_index] += 1.0;
                                                if reverb_buffer[reverb_index][progress_index] >= comb as f32 {
                                                    reverb_buffer[reverb_index][progress_index] = 0.0;
                                                }

                                                result += output / 8.0;
                                            }

                                            for next_index in 0..4 {

                                                let all: usize;
                                                all = match next_index {
                                                    0 => 556,
                                                    1 => 441,
                                                    2 => 341,
                                                    3 => 225,
                                                    _ => 333,
                                                };

                                                let start_index = next_index * 5000 + 40000;
                                                let progress_index = 60016  + next_index;
                                                let progress = reverb_buffer[reverb_index][progress_index] as usize;
                                                let bufout = reverb_buffer[reverb_index][start_index + progress];
                                                let output = -1.0 * result + bufout;
                                                
                                                reverb_buffer[reverb_index][start_index + progress] = 
                                                result + bufout * all_pass_feedback;

                                                reverb_buffer[reverb_index][progress_index] += 1.0;
                                                if reverb_buffer[reverb_index][progress_index] >= all as f32 {
                                                    reverb_buffer[reverb_index][progress_index] = 0.0;
                                                }

                                                result = output;
                                            }

                                            result = wet * result + dry * original_result;
                                        }
                                        reverb_buffer_index += 1;
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Amplifier { multiplier } =>
                                    {
                                        result *= multiplier;
                                    },
                                    AudioEffect::Randomize {multiplier} =>
                                    {
                                        let mut rng = rand::rng();
                                        let small_gap = 1.0 - result.abs();
                                        let big_gap = 1.0 + (1.0 - (1.0 - result.abs()));
                                        if multiplier <= small_gap {
                                            result += rng.random_range(-1.0 * multiplier..multiplier);
                                        }
                                        else {
                                            if result < 0.0 {
                                                result += rng.random_range(-1.0 * small_gap..f32::min(big_gap, multiplier));
                                            }
                                            else {
                                                result += rng.random_range(-1.0 * f32::min(big_gap, multiplier)..small_gap);
                                            }
                                        }
                                    },
                                    AudioEffect::Rounding {decimal_rounding} =>
                                    {
                                        let round_power = f32::powf(10.0, decimal_rounding);
                                        let mut rounded = result * round_power;
                                        rounded = rounded.round();
                                        result = rounded / round_power;
                                    },
                                    AudioEffect::Compressor { compression_level, compression_cap } =>
                                    {
                                        result = f32::clamp(
                                            result / f32::lerp(1.0, result, f32::min(result * compression_level, 1.0)),
                                            compression_cap * -1.0,
                                            compression_cap);
                                    },
                                }

                                if matches!(*effect, AudioEffect::LowPass { .. }) ||
                                matches!(*effect, AudioEffect::HighPass { .. }) ||
                                matches!(*effect, AudioEffect::BandPass { .. }) ||
                                matches!(*effect, AudioEffect::Notch { .. }) ||
                                matches!(*effect, AudioEffect::AllPass { .. }) ||
                                matches!(*effect, AudioEffect::PeakingEQ { .. }) ||
                                matches!(*effect, AudioEffect::LowShelf { .. }) ||
                                matches!(*effect, AudioEffect::HighShelf { .. })
                                {
                                    if let Some(filter_vec) = all_filter_buffers.get_mut(*id as usize) {
                                        let index = effect_index * 2 + (emitter_channel as usize % 2);
                                        filter_vec[index][0] = filter_vec[effect_index][1];
                                        filter_vec[index][1] = filter_vec[effect_index][2];
                                        filter_vec[index][2] = result;
                                        filter_vec[index][3] = filter_vec[effect_index][4];
                                        filter_vec[index][4] = filter_vec[effect_index][5];
                                        filter_vec[index][5] = 
                                            (b0/a0)*filter_vec[index][2] + (b1/a0)*filter_vec[index][1] + (b2/a0)*filter_vec[index][0]
                                            - (a1/a0)*filter_vec[index][4] - (a2/a0)*filter_vec[index][3];
                                        result = filter_vec[index][5];
                                    }

                                    effect_index += 1;
                                }
                            }
                        }

                        if emitter_channel == 0 {
                            *emitter_previous_mono_result = result;
                        }

                        if emitter_channel == 1 && stereo_processing == false {
                            result = *emitter_previous_mono_result;
                        }

                        // Get an idea of how loud an audio signal is in the moment
                        if emitter_channel == 1 {
                            if raw_sample_volumes[*id as usize] < result.abs() {
                                raw_sample_volumes[*id as usize] = result.abs();
                            } else if raw_sample_volumes[*id as usize] > 0.0 {
                                raw_sample_volumes[*id as usize] -= 0.000001;
                            }
                        }


                        if emitter_info.high_frequncy_attenuation < 20500.0 { 
                            if let Some(frequency_attenuation_buffer) = all_frequency_attenuation_buffers.get_mut(*id as usize){ 
                                let pi = 3.14159265359;
                                let cutoff_frequency : f32;// = 20500.0;

                                let mut attenuation_value: f32;
                                if (*emitter_info).attenuation == AttenuationType::Logarithmic {
                                    attenuation_value = 1.0 / ((*emitter_pos).distance(listener_position) / (*emitter_info).attenuation_min).max(1.0).squared();
                                }
                                else {
                                    attenuation_value = 1.0 - (((*emitter_pos).distance(listener_position) - (*emitter_info).attenuation_min).max(0.0) / (*emitter_info).attenuation_max);
                                }

                                if attenuation_value < 0.0{
                                    attenuation_value = 0.0;
                                } 

                                if emitter_channel == 0 {
                                    cutoff_frequency = f32::lerp(emitter_info.high_frequncy_attenuation, 20500.0, attenuation_value.powf(2.0));
                                }
                                else {
                                    cutoff_frequency = f32::lerp(emitter_info.high_frequncy_attenuation, 20500.0, attenuation_value.powf(2.0));
                                }
                                let tan = f32::tan(pi * cutoff_frequency / 44100.0);
                                let a1 = (tan - 1.0) / (tan + 1.0);

                                //for c in (0..2) {
                                    //for n in (0..1024) {
                                let mut c = 0;
                                if emitter_channel == 1 {
                                    c = 1;
                                }
                                let input_sample = result;
                                let allpass_sample = a1 * input_sample + frequency_attenuation_buffer[c];
                                frequency_attenuation_buffer[c] = input_sample - a1 * allpass_sample;

                                let filter_output = 0.5 * (input_sample + allpass_sample);
                                result = result.lerp(filter_output, emitter_info.spatial_panning);
                                
                            }
                        }



                        let mut left_value: f32;
                        if (*emitter_info).attenuation == AttenuationType::Logarithmic {
                            left_value = 1.0 / ((*emitter_pos).distance(listener_position) / (*emitter_info).attenuation_min).max(1.0).squared();
                        }
                        else {
                            left_value = 1.0 - (((*emitter_pos).distance(listener_position) - (*emitter_info).attenuation_min).max(0.0) / (*emitter_info).attenuation_max);
                        }

                        if left_value < 0.0{
                            left_value = 0.0;
                        }

                        if audio_output_type == AudioProcessorOutputType::Stereo {
                            let left_dot = ((listener_right * -1.0).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;
                            if left_dot.is_nan() == false{
                                left_value *= left_dot;
                            }
                            if emitter_info.hrtf{
                                let hrtf_left_dot = (((listener_right * -1.0 + listener_up + listener_forward * 0.5).normalize()
                                    ).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;
                                if hrtf_left_dot.is_nan() {
                                    *emitter_side_left = 1.0;
                                }
                                else {
                                    *emitter_side_left = (*emitter_side_left).lerp(hrtf_left_dot, 0.001);
                                }
                            }
                        }

                        *emitter_left = (*emitter_left).lerp(left_value, 0.00005);
                        *emitter_left = (*emitter_left).lerp(((emitter_info.stereo_panning.clamp(-1.0, 1.0) * -1.0) + 1.0).min(1.0), 1.0 - emitter_info.spatial_panning);

                        let mut right_value: f32;
                        if (*emitter_info).attenuation == AttenuationType::Logarithmic {
                            right_value = 1.0 / ((*emitter_pos).distance(listener_position) / (*emitter_info).attenuation_min).max(1.0).squared();
                        }
                        else {
                            right_value = 1.0 - (((*emitter_pos).distance(listener_position) - (*emitter_info).attenuation_min).max(0.0) / (*emitter_info).attenuation_max);
                        }

                        if right_value < 0.0{
                            right_value = 0.0;
                        }
                        if audio_output_type == AudioProcessorOutputType::Stereo {
                            let right_dot = ((listener_right).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;
                            if right_dot.is_nan() == false{
                                right_value *= right_dot;
                            }
                            if emitter_info.hrtf{
                                let hrtf_right_dot = (((listener_right + listener_up + listener_forward * 0.5).normalize()
                                    ).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;
                                if hrtf_right_dot.is_nan() {
                                    *emitter_side_right = 1.0;
                                }
                                else {
                                    *emitter_side_right = (*emitter_side_right).lerp(hrtf_right_dot, 0.001);
                                }
                            }
                        }
                        *emitter_right = (*emitter_right).lerp(right_value, 0.00005);
                        *emitter_right = (*emitter_right).lerp((emitter_info.stereo_panning.clamp(-1.0, 1.0) + 1.0).min(1.0), 1.0 - emitter_info.spatial_panning);


                        if audio_output_type == AudioProcessorOutputType::Surround {
                            for speaker_channel in 0..8 {
                                let mut distance_value: f32;
                                if (*emitter_info).attenuation == AttenuationType::Logarithmic {
                                    distance_value = 1.0 / ((*emitter_pos).distance(listener_position) / (*emitter_info).attenuation_min).max(1.0).squared();
                                }
                                else {
                                    distance_value = 1.0 - (((*emitter_pos).distance(listener_position) - (*emitter_info).attenuation_min).max(0.0) / (*emitter_info).attenuation_max);
                                }

                                if distance_value < 0.0{
                                    distance_value = 0.0;
                                }
                                let direction = (*emitter_pos - listener_position).normalize();
                                //let right_dot = ((listener_right).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;
                                //let forward_dot = ((listener_forward).dot((*emitter_pos - listener_position).normalize()) + 1.0) / 2.0;

                                let dot = match speaker_channel {
                                    0 => (((listener_right * -1.0 + listener_forward).normalize()).dot(direction) + 1.0) / 2.0,
                                    1 => (((listener_right + listener_forward).normalize()).dot(direction) + 1.0) / 2.0,
                                    2 => ((listener_forward).dot(direction) + 1.0) / 2.0,
                                    3 => 1.0,
                                    4 => (((listener_right * -1.0 + listener_forward * -1.0).normalize()).dot(direction) + 1.0) / 2.0,
                                    5 => (((listener_right + listener_forward * -1.0).normalize()).dot(direction) + 1.0) / 2.0,
                                    6 => ((listener_right * -1.0).dot(direction) + 1.0) / 2.0,
                                    7 => ((listener_right).dot(direction) + 1.0) / 2.0,
                                    _ => 1.0,
                                };

                                if dot.is_nan() {
                                    distance_value *= 1.0;
                                } else {
                                    distance_value *= dot;
                                }

                                match speaker_channel {
                                    0 => {
                                        *emitter_left = (*emitter_left).lerp(distance_value, 0.001);
                                        *emitter_left = (*emitter_left).lerp(emitter_info.surround_panning[0].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    1 => {
                                        *emitter_right = (*emitter_right).lerp(distance_value, 0.001);
                                        *emitter_right = (*emitter_right).lerp(emitter_info.surround_panning[1].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    2 => {
                                        *emitter_center = (*emitter_center).lerp(distance_value, 0.001);
                                        *emitter_center = (*emitter_center).lerp(emitter_info.surround_panning[2].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    3 => {
                                        *emitter_subwoofer = (*emitter_subwoofer).lerp(distance_value, 0.001);
                                        *emitter_subwoofer = (*emitter_subwoofer).lerp(emitter_info.surround_panning[3].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    4 => {
                                        *emitter_back_left = (*emitter_back_left).lerp(distance_value, 0.001);
                                        *emitter_back_left = (*emitter_back_left).lerp(emitter_info.surround_panning[4].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    5 => {
                                        *emitter_back_right = (*emitter_back_right).lerp(distance_value, 0.001);
                                        *emitter_back_right = (*emitter_back_right).lerp(emitter_info.surround_panning[5].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    6 => {
                                        *emitter_side_left = (*emitter_side_left).lerp(distance_value, 0.001);
                                        *emitter_side_left = (*emitter_side_left).lerp(emitter_info.surround_panning[6].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    7 => {
                                        *emitter_side_right = (*emitter_side_right).lerp(distance_value, 0.001);
                                        *emitter_side_right = (*emitter_side_right).lerp(emitter_info.surround_panning[7].clamp(0.0, 1.0), 1.0 - emitter_info.spatial_panning);
                                    },
                                    _ => {},
                                }
                            }
                        }


                        let play_pos_change_smoothing = f32::cos((play_pos_change as f32 / 50.0) * 3.14159265359) / 2.0;
                        let play_toggle_smoothing = f32::cos((play_toggle as f32 / 50.0) * 3.14159265359) / 2.0;

                        if reorder_priority_levels < total_emitters {
                            if sorted_emitter_priority_levels.contains(&(emitter_info.priority)) == false {
                                if sorted_emitter_priority_levels.len() == 0 {
                                    sorted_emitter_priority_levels.push(emitter_info.priority);
                                }
                                else {
                                    let mut insert_where = -1;
                                    for x in sorted_emitter_priority_levels.iter().enumerate() {
                                        if emitter_info.priority > *(x.1) {
                                            insert_where = x.0 as i32;
                                            break;
                                        }
                                    }
                                    if insert_where < 0 {
                                        sorted_emitter_priority_levels.push(emitter_info.priority);
                                    }
                                    else {
                                        sorted_emitter_priority_levels.insert(insert_where as usize,emitter_info.priority);
                                    }
                                }
                            } 
                            reorder_priority_levels += 1;
                        }

                        let signal_lr: f32;
                        let signal_csw: f32;
                        let signal_rlr: f32;
                        let signal_slr: f32;

                        if emitter_info.hrtf && audio_output_type == AudioProcessorOutputType::Stereo {
                            if let Some(hrtf_buffer) = all_hrtf_buffers.get_mut(*id as usize){ 
                                let pi = 3.14159265359;
                                let cutoff_frequency : f32; // = 20500.0;
                                if emitter_channel == 0 {
                                    cutoff_frequency = f32::lerp(750.0, 20500.0, (*emitter_side_left).powf(4.0));
                                }
                                else {
                                    cutoff_frequency = f32::lerp(750.0, 20500.0, (*emitter_side_right).powf(4.0));
                                }
                                let tan = f32::tan(pi * cutoff_frequency / 44100.0);
                                let a1 = (tan - 1.0) / (tan + 1.0);

                                let mut c = 0;
                                if emitter_channel == 1 {
                                    c = 1;
                                }
                                let input_sample = result;
                                let allpass_sample = a1 * input_sample + hrtf_buffer[c];
                                hrtf_buffer[c] = input_sample - a1 * allpass_sample;

                                let filter_output = 0.5 * (input_sample + allpass_sample);
                                result = result.lerp(filter_output, emitter_info.spatial_panning);
                            }
                        }

                        if emitter_channel == 0 {
                            signal_lr = result * *emitter_left * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                            if audio_output_type == AudioProcessorOutputType::Surround {
                                signal_csw = result * *emitter_center * emitter_info.volume * play_pos_change_smoothing  * play_toggle_smoothing;
                                signal_rlr = result * *emitter_back_left * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                                signal_slr = result * *emitter_side_left * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                            } else {
                                signal_csw = signal_lr;
                                signal_rlr = signal_lr;
                                signal_slr = signal_lr;
                            }
                            for (send_id, send_percent) in emitter_info.send_levels.iter().enumerate() {
                                sorted_emitter_signals.push((signal_lr, signal_csw, signal_rlr, signal_slr, *send_percent, send_id));
                            }
                        }
                        else{
                            signal_lr = result * *emitter_right * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                            if audio_output_type == AudioProcessorOutputType::Surround {
                                signal_csw = result * *emitter_subwoofer * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                                signal_rlr = result * *emitter_back_right * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                                signal_slr = result * *emitter_side_right * emitter_info.volume * play_pos_change_smoothing * play_toggle_smoothing;
                            }
                            else {
                                signal_csw = signal_lr;
                                signal_rlr = signal_lr;
                                signal_slr = signal_lr;
                            }
                            for (send_id, send_percent) in emitter_info.send_levels.iter().enumerate() {
                                sorted_emitter_signals.push((signal_lr, signal_csw, signal_rlr, signal_slr, *send_percent, send_id));
                            }
                        }              

                        if play_toggle > 0 {
                            if let Some(playing_toggle_value) = playing_toggle.get_mut(*id as usize) {
                                *playing_toggle_value += 1;
                                if *playing_toggle_value > 50 {
                                    *playing_toggle_value = 0;
                                }
                            }
                        }

                    }
                } 
                else {
                    if let Some(res_id) = emitter_info.res_id {
                        if let Some(val) = play_position_changed.get_mut(*id as usize) {
                            if *val > 0 {
                                if emitter_info.realtime_decoding {
                                    let fraction = emitter_info.play_position - emitter_info.play_position.floor();
                                    let mut decoder_index = 0;
                                    if let Some(decoder_data_index) = all_audio_decoders_lookups.get(res_id as usize) {
                                        decoder_index = *decoder_data_index;
                                    }
                                    let current_decoder: &mut AudioDecoder = all_audio_decoders.get_mut(decoder_index).unwrap();
                                    let _ = current_decoder.format.seek(symphonia::core::formats::SeekMode::Coarse,
                                        symphonia::core::formats::SeekTo::Time 
                                        { time: Time::new(emitter_info.play_position as u64, fraction as f64), //(1000000000.0 * nano_seconds as f64)), 
                                            track_id: Some(current_decoder.track)});
                                    current_decoder.decoder.reset();
                                    if let Some(decoder_data) = all_audio_decoders.get(decoder_index) {
                                        (*emitter_progress) = emitter_info.play_position.max(0.0) as f64 * decoder_data.rate as f64;
                                    }
                                }
                                else {
                                    if let Some(sample_data) = all_audio_samples.get(res_id as usize) {
                                        if sample_data.0.len() > 0 {
                                            (*emitter_progress) = emitter_info.play_position.max(0.0) as f64 * sample_data.2 as f64;
                                        }
                                    }
                                }
                            }
                            *val = 0;
                        }
                    }
                }
            }

            emitter_channel += 1;
            if emitter_channel > 1{
                emitter_channel = 0;
            }
 
            // Sum up all sample data sent to each bus
            for (sample_value, sample_value_1, sample_value_2,sample_value_3, 
                send_percent, send_id) in sorted_emitter_signals.iter() {
                sample_values_sum[*send_id] += sample_value * *send_percent;
                sample_values_1_sum[*send_id] += sample_value_1 * *send_percent;
                sample_values_2_sum[*send_id] += sample_value_2 * *send_percent;
                sample_values_3_sum[*send_id] += sample_value_3 * *send_percent;
            }
            
            // Put those sample sums into the right bus buffers
            for x in 0..audio_bus_map.len() {
                sample_values_sum[x] = f32::clamp(sample_values_sum[x], -1.0, 1.0);
                sample_values_1_sum[x] = f32::clamp(sample_values_1_sum[x], -1.0, 1.0);
                sample_values_2_sum[x] = f32::clamp(sample_values_2_sum[x], -1.0, 1.0);
                sample_values_3_sum[x] = f32::clamp(sample_values_3_sum[x], -1.0, 1.0);
                if buffer_progress % 2 == 0 {
                    bus_buffers[x * 4][buffer_progress] = sample_values_sum[x];
                    bus_buffers[x * 4 + 1][buffer_progress] = sample_values_1_sum[x];
                    bus_buffers[x * 4 + 2][buffer_progress] = sample_values_2_sum[x];
                    bus_buffers[x * 4 + 3][buffer_progress] = sample_values_3_sum[x];
                }
                else {
                    bus_buffers[x * 4][buffer_progress] = sample_values_sum[x];
                    bus_buffers[x * 4 + 1][buffer_progress] = sample_values_1_sum[x];
                    bus_buffers[x * 4 + 2][buffer_progress] = sample_values_2_sum[x];
                    bus_buffers[x * 4 + 3][buffer_progress] = sample_values_3_sum[x];
                }
            }

            sorted_emitter_signals.clear();
            

            // After processing all emitters, we route the audio through the bus hierarchy 
            for current_hierarchy_level in (0..deepest_bus_hierarchy_level.max(1)).rev() {
                for (_bus_index, bus_info) in audio_bus_map.iter_mut() {
                    if bus_info.hierarchy_level == current_hierarchy_level {
                        let pi = 3.14159265359;
                        let mut last_left_result = 0.0;
                        let mut last_right_result = 0.0;
                        //for x in 0..1024 {
                        for channel_pair in 0..4 {

                            // Duplicate work done on stereo audio channels to the extra channels
                            // when we don't support surround. That way we dont waste time individually
                            // processing those channels.
                            let mut duplicate_work = false;
                            match bus_info.output{
                                AudioBusOutputType::LR => {
                                    if channel_pair > 0 {
                                        duplicate_work = true;
                                    }
                                },
                                AudioBusOutputType::LRCSW => {
                                    if channel_pair > 1 {
                                        duplicate_work = true;
                                    }
                                },
                                AudioBusOutputType::LRCSWSideLR => {
                                    if channel_pair > 2 {
                                        duplicate_work = true;
                                    }
                                },
                                AudioBusOutputType::LRCSWSideLRRearLR => {}
                            }
                            if duplicate_work {
                                let mut result = last_left_result;
                                if buffer_progress % 2 == 1 {
                                    result = last_right_result;
                                }
                                if bus_info.id == 0 {
                                    let mut result_index = f32::floor(buffer_progress as f32 / 2.0) as usize * 8 + channel_pair * 2;
                                    result_index += buffer_progress % 2;
                                    out_buffer[0][result_index] = result;
                                }
                                else {
                                    bus_buffers[bus_info.id as usize  * 4 + channel_pair][buffer_progress] += result;
                                }
                                continue;
                            }
                            //if channel_pair > 0 {
                            //    continue;
                            //}

                            let mut b0 = 0.0;
                            let mut b1 = 0.0;
                            let mut b2 = 0.0;
                            let mut a0 = 0.0;
                            let mut a1 = 0.0;
                            let mut a2 = 0.0;

                            let mut effect_index = 0;
                            let mut reverb_buffer_index = 0;
                            let mut fft_buffer_index = 0;
                            let mut delay_buffer_index = 0;
                            let mut oscillation_time_index = 0;
                            //let mut result = in_buffers[bus_info.id as usize * 4 + channel_pair][x];
                            let mut result = bus_buffers[bus_info.id as usize  * 4 + channel_pair][buffer_progress];

                            // Process effects on the bus. This is more efficient than processing effects per emitter
                            // since this can be applied to many emitters.
                            for effect in &bus_info.effects {
                                if matches!(*effect, AudioEffect::Widen { .. }) ||
                                matches!(*effect, AudioEffect::Chorus { .. }) ||
                                matches!(*effect, AudioEffect::Delay { .. }) ||
                                matches!(*effect, AudioEffect::Reverb { .. }) ||
                                matches!(*effect, AudioEffect::PitchShifter { .. })
                                {
                                    if let Some(delay_buffer_vec) = bus_delay_buffers.get_mut(&bus_info.id) {
                                        for (buffer_index, delay_buffer) in delay_buffer_vec.iter_mut().enumerate() {
                                            //Delay buffer has 2 seconds * 2 channels worth of data
                                            if delay_buffer.len() > (44100 * 2 * 2 as u32) as usize {
                                                delay_buffer.drain(0..88200);
                                            }
                                            //Add current sample to delay buffers
                                            if buffer_index % 4 == channel_pair {
                                                delay_buffer.push(result);
                                            }
                                        }
                                    }
                                }

                                match *effect {
                                    AudioEffect::LowPass { frequency_cutoff, q_factor } =>
                                    { //LPF
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = (1.0 - f32::cos(w0)) / 2.0;
                                        b1 = 1.0 - f32::cos(w0);
                                        b2 = (1.0 - f32::cos(w0)) / 2.0;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::HighPass { frequency_cutoff, q_factor } =>
                                    { //HPR
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = (1.0 + f32::cos(w0)) / 2.0;
                                        b1 = -(1.0 + f32::cos(w0));
                                        b2 = (1.0 + f32::cos(w0)) / 2.0;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::BandPass { center_frequency, band_width } =>
                                    { //BPF
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));

                                        b0 = alpha_bw;
                                        b1 = 0.0;
                                        b2 = -alpha_bw;
                                        a0 = 1.0 + alpha_bw;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw;
                                    },
                                    AudioEffect::Notch { center_frequency, band_width } =>
                                    { //Notch
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));
                                        
                                        b0 = 1.0;
                                        b1 = -2.0 * f32::cos(center_w0);
                                        b2 = 1.0;
                                        a0 = 1.0 + alpha_bw;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw;
                                    },
                                    AudioEffect::AllPass { frequency_cutoff, q_factor} => 
                                    { //APF
                                        let w0 = 2.0*pi*frequency_cutoff/44100.0;
                                        let alpha = f32::sin(w0)/(2.0 * q_factor);

                                        b0 = 1.0 - alpha;
                                        b1 = -2.0 * f32::cos(w0);
                                        b2 = 1.0 + alpha;
                                        a0 = 1.0 + alpha;
                                        a1 = -2.0 * f32::cos(w0);
                                        a2 = 1.0 - alpha;
                                    },
                                    AudioEffect::PeakingEQ { center_frequency, band_width, db_gain } =>
                                    { //PeakingEQ
                                        let center_w0 = 2.0*pi*center_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_bw = f32::sin(center_w0)*f32::sinh( f32::ln(2.0)/2.0 * band_width * center_w0/f32::sin(center_w0));

                                        b0 = 1.0 + alpha_bw * amp;
                                        b1 = -2.0 * f32::cos(center_w0);
                                        b2 = 1.0 - alpha_bw * amp;
                                        a0 = 1.0 + alpha_bw / amp;
                                        a1 = -2.0 * f32::cos(center_w0);
                                        a2 = 1.0 - alpha_bw / amp;
                                    },
                                    AudioEffect::LowShelf { shelving_mid_frequency, slope, db_gain } =>
                                    { //LowShelf
                                        let w0 = 2.0*pi*shelving_mid_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_s = f32::sin(w0)/2.0 * f32::sqrt((amp + 1.0/amp)*(1.0/slope - 1.0) + 2.0);

                                        b0 = amp * ((amp+1.0) - (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s);
                                        b1 = 2.0 * amp * ((amp-1.0) - (amp+1.0) * f32::cos(w0));
                                        b2 = amp * ((amp+1.0) - (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s);
                                        a0 = (amp+1.0) + (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s;
                                        a1 = -2.0 * ((amp-1.0) + (amp+1.0)*f32::cos(w0));
                                        a2 = (amp+1.0) + (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s;
                                    },
                                    AudioEffect::HighShelf { shelving_mid_frequency, slope, db_gain } =>
                                    { //HighShelf
                                        let w0 = 2.0*pi*shelving_mid_frequency/44100.0;
                                        let amp = f32::powf(1.010, db_gain/40.0);
                                        let alpha_s = f32::sin(w0)/2.0 * f32::sqrt((amp + 1.0/amp)*(1.0/slope - 1.0) + 2.0);

                                        b0 = amp * ((amp+1.0) + (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s);
                                        b1 = -2.0 * amp * ((amp-1.0) + (amp+1.0) * f32::cos(w0));
                                        b2 = amp * ((amp+1.0) + (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s);
                                        a0 = (amp+1.0) - (amp-1.0) * f32::cos(w0) + 2.0 * f32::sqrt(amp) * alpha_s;
                                        a1 = 2.0 * ((amp-1.0) - (amp+1.0) * f32::cos(w0));
                                        a2 = (amp+1.0) - (amp-1.0) * f32::cos(w0) - 2.0 * f32::sqrt(amp) * alpha_s;
                                    },
                                    AudioEffect::Widen {multiplier} =>
                                    {
                                        // Haas Effect
                                        let index = delay_buffer_index * 4 + channel_pair;
                                        if let Some(delay_buffer) = bus_delay_buffers.get_mut(&bus_info.id) {
                                            if buffer_progress % 2 == 1 {
                                                if((delay_buffer[index].len() - 1) as i32) - (132.2 * multiplier) as i32 > 0 {
                                                    result = delay_buffer[index][(delay_buffer[index].len() - 1) - (132.2 * multiplier) as usize];
                                                }
                                            }
                                        }
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Chorus { delay, input_volume, voice_count, oscillation_speed } =>
                                    {
                                        let oscillation_index = oscillation_time_index * 4 + channel_pair;
                                        let delay_index = delay_buffer_index * 4 + channel_pair;
                                        if let Some(oscillation_times) = bus_oscillation_times.get_mut(&bus_info.id){
                                            if let Some(delay_buffer) = bus_delay_buffers.get_mut(&bus_info.id) {
                                                let spacing = delay; //32768.0;
                                                result *= input_volume;

                                                for i in 0..voice_count{
                                                    oscillation_times[oscillation_index] += oscillation_speed;//0.000001;
                                                    //let accumulation_distance = 32768 / powf(1.05, i as f32) as usize;
                                                    //accumulate += accumulation_distance;
                                                    if((delay_buffer[delay_index].len() as i32 - 1)) - (i as i32  * spacing) > 0 {

                                                        let mut gap = i as f32 * (spacing as f32 / 2.0 + (spacing as f32 / 2.0) * f32::sin(oscillation_times[oscillation_index] + i as f32));
                                                        if (buffer_progress % 2 == 0 && gap % 2.0 != 0.0) || (buffer_progress % 2 == 1 && gap % 2.0 == 0.0) {
                                                            gap -= 1.0;
                                                        }
                                                        result += delay_buffer[delay_index][(delay_buffer[delay_index].len() - 1) - gap as usize] * 0.6;
                                                    }
                                                }
                                            }
                                        }
                                        oscillation_time_index += 1;
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Delay { delay, input_volume, voice_count} =>
                                    {
                                        let index = delay_buffer_index * 4 + channel_pair;
                                        if let Some(delay_buffer) = bus_delay_buffers.get_mut(&bus_info.id) {
                                            let mut accumulate = 0;
                                            result *= input_volume;

                                            for i in 0..voice_count{
                                                //let accumulation_distance = 32768 / powf(1.05, i as f32) as usize;
                                                let accumulation_distance = (delay as usize) / powf(1.05, i as f32) as usize;
                                                accumulate += accumulation_distance;
                                                if((delay_buffer[index].len() as i32 - 1)) - (accumulate as i32) > 0 {
                                                    result += delay_buffer[index][(delay_buffer[index].len() - 1) - accumulate] 
                                                    / ((((i as f32) / 1.05) + 1.0) * 2.0);
                                                    
                                                }
                                            }
                                            let _ = result.clamp(-input_volume, input_volume);
                                        }
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Distortion { multiplier, distortion_cap } =>
                                    {
                                        result *= multiplier;
                                        result = result.clamp(-1.0 * distortion_cap, distortion_cap);
                                    },
                                    AudioEffect::PitchShifter { semitones } =>
                                    {
                                        let oscillation_index = oscillation_time_index * 4 + channel_pair;
                                        let delay_index = delay_buffer_index * 4 + channel_pair;
                                        let fft_index = fft_buffer_index * 4 + channel_pair;
                                        let window_size = 4096;
                                        if let Some(fft_buffer) = bus_fft_buffers.get_mut(&bus_info.id) {
                                            if let Some(delay_buffer) = bus_delay_buffers.get_mut(&bus_info.id) {
                                                if let Some(oscillation_times) = bus_oscillation_times.get_mut(&bus_info.id){
                                                    if delay_buffer[delay_index].len() == window_size 
                                                    || oscillation_times[oscillation_index] == window_size as f32 /4.0
                                                    || oscillation_times[oscillation_index] == window_size as f32 {

                                                        let mut real_planner = RealFftPlanner::<f32>::new();
                                                        let r2c = real_planner.plan_fft_forward(window_size/2);
                                                        let r2c2 = real_planner.plan_fft_forward(window_size/2);
                                                        let indata = delay_buffer[delay_index][(delay_buffer[delay_index].len() - window_size)..].to_vec();
                                                        let mut spectrum = r2c.make_output_vec();
                                                        let mut spectrum2 = r2c.make_output_vec();
                                                        let semitones_in_an_octave = 12.0;

                                                        let mut indata0 : Vec<f32> = Default::default();
                                                        let mut indata1 : Vec<f32> = Default::default();
                                                        for x in 0..window_size {
                                                            if x % 2 == 1 {
                                                                indata0.push(indata[x]);
                                                            } else {
                                                                indata1.push(indata[x]);
                                                            }
                                                        }

                                                        for x in 0..window_size/2 {
                                                            indata0[x] /= 1024.0;
                                                            indata1[x] /= 1024.0;
                                                            indata0[x] *= 0.5 - 0.5 * f32::cos( (2.0 * pi * x as f32) / ((window_size as f32/2.0) - 1.0));
                                                            indata1[x] *= 0.5 - 0.5 * f32::cos( (2.0 * pi * x as f32) / ((window_size as f32/2.0) - 1.0));
                                                        }
                                                        r2c.process(&mut indata0, &mut spectrum).unwrap();
                                                        r2c2.process(&mut indata1, &mut spectrum2).unwrap();

                                                        let c2r = real_planner.plan_fft_inverse(window_size/2);
                                                        let c2r2 = real_planner.plan_fft_inverse(window_size/2);
                                                        let mut outdata1 = c2r.make_output_vec();
                                                        let mut outdata2 = c2r2.make_output_vec();

                                                        for ch in 0..2 {
                                                            let scaling = f32::powf(2.0, (semitones * -1.0) / semitones_in_an_octave);

                                                            if scaling < 1.0 {
                                                                for x in (0..(window_size/4 + 1)).rev() {
                                                                    let new_sample = x as f32 * scaling;
                                                                    let new_sample_floor = new_sample.floor();
                                                                    let new_sample_ceil = new_sample.ceil();
                                                                    let new_sample_lerp = new_sample - new_sample_floor;
                                                                    if ch == 0 {
                                                                        spectrum[x] = Complex{
                                                                            re: f32::lerp(spectrum[new_sample_floor as usize].re, spectrum[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum[new_sample_floor as usize].im, spectrum[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    else {
                                                                        spectrum2[x] = Complex{
                                                                            re: f32::lerp(spectrum2[new_sample_floor as usize].re, spectrum2[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum2[new_sample_floor as usize].im, spectrum2[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    //}
                                                                }
                                                            }
                                                            else {
                                                                for x in 0..(window_size/4 + 1) {
                                                                    let new_sample = x as f32 * scaling;
                                                                    let new_sample_floor = new_sample.floor();
                                                                    let new_sample_ceil = new_sample.ceil();
                                                                    let new_sample_lerp = new_sample - new_sample_floor;
                                                                    if new_sample_ceil > (window_size as f32 / 4.0) {
                                                                        break;
                                                                    }
                                                                    if ch == 0 {
                                                                        spectrum[x] = Complex{
                                                                            re: f32::lerp(spectrum[new_sample_floor as usize].re, spectrum[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum[new_sample_floor as usize].im, spectrum[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    else {
                                                                        spectrum2[x] = Complex{
                                                                            re: f32::lerp(spectrum2[new_sample_floor as usize].re, spectrum2[new_sample_ceil as usize].re, new_sample_lerp),
                                                                            im: f32::lerp(spectrum2[new_sample_floor as usize].im, spectrum2[new_sample_ceil as usize].im, new_sample_lerp)
                                                                        };
                                                                    }
                                                                    //}
                                                                }
                                                            }
                                                            if ch == 0 {
                                                                spectrum[window_size/4] = Complex {re: 0.0, im: 0.0};
                                                            }
                                                            else {
                                                                spectrum2[window_size/4] = Complex {re: 0.0, im: 0.0};
                                                            }

                                                            // inverse transform the spectrum back to a real-valued signal
                                                            if ch == 0 {
                                                                c2r.process(&mut spectrum, &mut outdata1).unwrap();
                                                            } 
                                                            else {
                                                                c2r2.process(&mut spectrum2, &mut outdata2).unwrap();
                                                            }
                                                        }

                                                        let mut outdata: Vec<f32> = Default::default();
                                                        for index in 0..(window_size/2) {
                                                            outdata.push(outdata1[index] * (0.5 - 0.5 * f32::cos( (2.0 * pi * index as f32) / ((window_size as f32/2.0) - 1.0))) );
                                                            outdata.push(outdata2[index] * (0.5 - 0.5 * f32::cos( (2.0 * pi * index as f32) / ((window_size as f32/2.0) - 1.0))) );
                                                        }


                                                        if fft_buffer[fft_index * 4].len() == 0 {
                                                            fft_buffer[fft_index * 4].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 1].len() == 0 {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 1][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_index * 4 + 1].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 2].len() == 0 {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 2][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == window_size / 2 &&
                                                                fft_buffer[fft_index * 4 + 1].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_index * 4 + 2].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 3].len() == 0 {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 3][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == window_size / 4 &&
                                                                fft_buffer[fft_index * 4 + 1].len() == window_size / 2 &&
                                                                fft_buffer[fft_index * 4 + 2].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_index * 4 + 3].len() == window_size {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 1].len() == window_size / 4 &&
                                                                fft_buffer[fft_index * 4 + 2].len() == window_size / 2 &&
                                                                fft_buffer[fft_index * 4 + 3].len() == (window_size / 4) * 3  {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 1][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == (window_size / 4) * 3  &&
                                                                fft_buffer[fft_index * 4 + 1].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 2].len() == window_size / 4 &&
                                                                fft_buffer[fft_index * 4 + 3].len() == window_size / 2  {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 2][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }
                                                        else if fft_buffer[fft_index * 4].len() == window_size / 2  &&
                                                                fft_buffer[fft_index * 4 + 1].len() == (window_size / 4) * 3 &&
                                                                fft_buffer[fft_index * 4 + 2].len() == window_size &&
                                                                fft_buffer[fft_index * 4 + 3].len() == window_size / 4  {
                                                            fft_buffer[fft_index * 4].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 1].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 2].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].drain(0..(window_size/4));
                                                            fft_buffer[fft_index * 4 + 3].append(&mut outdata);
                                                            result = fft_buffer[fft_index * 4 + 3][0];
                                                            oscillation_times[oscillation_index] = 0.0;
                                                        }

                                                    }

                                                    if let Some(oscillation_times) = bus_oscillation_times.get_mut(&bus_info.id){
                                                        result = 0.0;
                                                        if fft_buffer[fft_index * 4].len() > 0 {
                                                            result += fft_buffer[fft_index * 4][oscillation_times[oscillation_index] as usize];
                                                        }
                                                        if fft_buffer[fft_index * 4 + 1].len() > 0 {
                                                            result += fft_buffer[fft_index * 4 + 1][oscillation_times[oscillation_index] as usize];
                                                        }
                                                        if fft_buffer[fft_index * 4 + 2].len() > 0 {
                                                            result += fft_buffer[fft_index * 4 + 2][oscillation_times[oscillation_index] as usize];
                                                        }
                                                        if fft_buffer[fft_index * 4 + 3].len() > 0 {
                                                            result += fft_buffer[fft_index * 4 + 3][oscillation_times[oscillation_index] as usize];
                                                        }
                                                        if fft_buffer[fft_index * 4].len() > 0 || 
                                                            fft_buffer[fft_index * 4 + 1].len() > 0 ||
                                                            fft_buffer[fft_index * 4 + 2].len() > 0 ||
                                                            fft_buffer[fft_index * 4 + 3].len() > 0 {
                                                            oscillation_times[oscillation_index] += 1.0;
                                                        }
                                                    }
                                                
                                                }
                                            }
                                        }
                                        delay_buffer_index += 1;
                                        oscillation_time_index += 1;
                                        fft_buffer_index += 1;
                                    },
                                    AudioEffect::Reverb { fade, comb_filter_feedback, all_pass_feedback, wet, dry } =>
                                    {
                                        let original_result = result;
                                        let reverb_index = reverb_buffer_index * 8 + channel_pair + (4 * (buffer_progress % 2));
                                        if let Some(reverb_buffer) = bus_reverb_buffers.get_mut(&bus_info.id) {

                                            if reverb_buffer[reverb_index].len() == 0 {
                                                // reverb_buffer[reverb_index] = [[A 0..39999][B 40000...59999][C 60000...60007][D 60008...60015][E 60016...60020]]
                                                // A = comb-filter buffers
                                                // B = all-pass buffers
                                                // C = comb-filter buffer progresses
                                                // D = comb-filter filter stores
                                                // E = all-pass buffer progresses
                                                reverb_buffer[reverb_index].resize(5000 * 12 + 8 + 8 + 4, 0.0);
                                            }

                                            result /= 8.0;
                                            for next_index in 0..8 {

                                                let comb: usize;
                                                comb = match next_index {
                                                    0 => 1116,
                                                    1 => 1188,
                                                    2 => 1277,
                                                    3 => 1356,
                                                    4 => 1422,
                                                    5 => 1491,
                                                    6 => 1557,
                                                    7 => 1617,
                                                    _ => 1111,
                                                };

                                                let start_index = next_index * 5000;
                                                let progress_index = 60000 + next_index;
                                                let progress = reverb_buffer[reverb_index][progress_index] as usize;
                                                let filter_store = 60008 + next_index;
                                                let output = reverb_buffer[reverb_index][start_index + progress];

                                                let faded = output * (1.0-fade);

                                                reverb_buffer[reverb_index][filter_store] = 
                                                faded + reverb_buffer[reverb_index][start_index + progress] * fade;

                                                reverb_buffer[reverb_index][start_index + progress] = 
                                                result + reverb_buffer[reverb_index][filter_store] * comb_filter_feedback;

                                                reverb_buffer[reverb_index][progress_index] += 1.0;
                                                if reverb_buffer[reverb_index][progress_index] >= comb as f32 {
                                                    reverb_buffer[reverb_index][progress_index] = 0.0;
                                                }

                                                result += output / 8.0;
                                            }

                                            for next_index in 0..4 {

                                                let all: usize;
                                                all = match next_index {
                                                    0 => 556,
                                                    1 => 441,
                                                    2 => 341,
                                                    3 => 225,
                                                    _ => 333,
                                                };

                                                let start_index = next_index * 5000 + 40000;
                                                let progress_index = 60016 + next_index;
                                                let progress = reverb_buffer[reverb_index][progress_index] as usize;
                                                let bufout = reverb_buffer[reverb_index][start_index + progress];
                                                let output = -1.0 * result + bufout;
                                                
                                                reverb_buffer[reverb_index][start_index + progress] = 
                                                result + bufout * all_pass_feedback;

                                                reverb_buffer[reverb_index][progress_index] += 1.0;
                                                if reverb_buffer[reverb_index][progress_index] >= all as f32 {
                                                    reverb_buffer[reverb_index][progress_index] = 0.0;
                                                }

                                                result = output;
                                            }

                                            
                                            result = wet * result + dry * original_result;                     
                                        }
                                        reverb_buffer_index += 1;
                                        delay_buffer_index += 1;
                                    },
                                    AudioEffect::Amplifier { multiplier } =>
                                    {
                                        result *= multiplier;
                                    },
                                    AudioEffect::Randomize {multiplier} =>
                                    {
                                        let mut rng = rand::rng();
                                        let small_gap = 1.0 - result.abs();
                                        let big_gap = 1.0 + (1.0 - (1.0 - result.abs()));
                                        if multiplier <= small_gap {
                                            result += rng.random_range(-1.0 * multiplier..multiplier);
                                        }
                                        else {
                                            if result < 0.0 {
                                                result += rng.random_range(-1.0 * small_gap..f32::min(big_gap, multiplier));
                                            }
                                            else {
                                                result += rng.random_range(-1.0 * f32::min(big_gap, multiplier)..small_gap);
                                            }
                                        }
                                    },
                                    AudioEffect::Rounding {decimal_rounding} =>
                                    {
                                        let round_power = f32::powf(10.0, decimal_rounding);
                                        let mut rounded = result * round_power;
                                        rounded = rounded.round();
                                        result = rounded / round_power;
                                    },
                                    AudioEffect::Compressor { compression_level, compression_cap } =>
                                    {
                                        result = f32::clamp(
                                            result / f32::lerp(1.0, result, f32::min(result * compression_level, 1.0)),
                                            compression_cap * -1.0,
                                            compression_cap);
                                    },
                                }

                                if matches!(*effect, AudioEffect::LowPass { .. }) ||
                                matches!(*effect, AudioEffect::HighPass { .. }) ||
                                matches!(*effect, AudioEffect::BandPass { .. }) ||
                                matches!(*effect, AudioEffect::Notch { .. }) ||
                                matches!(*effect, AudioEffect::AllPass { .. }) ||
                                matches!(*effect, AudioEffect::PeakingEQ { .. }) ||
                                matches!(*effect, AudioEffect::LowShelf { .. }) ||
                                matches!(*effect, AudioEffect::HighShelf { .. })
                                {
                                    if let Some(filter_vec) = bus_filter_buffers.get_mut(&bus_info.id) {
                                        let index = effect_index * 8 + channel_pair + (4 * (buffer_progress % 2));
                                        filter_vec[index][0] = filter_vec[index][1];
                                        filter_vec[index][1] = filter_vec[index][2];
                                        filter_vec[index][2] = result;
                                        filter_vec[index][3] = filter_vec[index][4];
                                        filter_vec[index][4] = filter_vec[index][5];
                                        filter_vec[index][5] = 
                                            (b0/a0)*filter_vec[index][2] + (b1/a0)*filter_vec[index][1] + (b2/a0)*filter_vec[index][0]
                                            - (a1/a0)*filter_vec[index][4] - (a2/a0)*filter_vec[index][3];
                                        result = filter_vec[index][5];
                                    }

                                    effect_index += 1;
                                }
                            }

                            result *= bus_info.volume;
                            
                            if channel_pair == 0 {
                                if buffer_progress % 2 == 0 {
                                    last_left_result = result;
                                } 
                                else {
                                    last_right_result = result;
                                }
                            }

                            if bus_info.id == 0 {
                                // Master bus sends audio to 'out_buffer'
                                let mut result_index = f32::floor(buffer_progress as f32 / 2.0) as usize * 8 + channel_pair * 2;
                                result_index += buffer_progress % 2;
                                
                                out_buffer[0][result_index] = result;
                            }
                            else {
                                let mut send = bus_info.send_id;
                                if bus_info.send_id == bus_info.id {
                                    send = 0;
                                }
                                bus_buffers[send as usize  * 4 + channel_pair][buffer_progress] += result;
                            }
                        // }
                        }
                    }
                }
            }



            buffer_progress += 1;
            // Send audio buffer to MasterDecoder
            if buffer_progress >= BUFFER_SIZE / 4 {
                let mut v : Vec<f32> = Default::default();
                    v.extend_from_slice(&out_buffer[0]);

                    if clearing_loops == 0 {
                        let _ = task_completion_senders.send(out_buffer[0]);
                    }

                    out_buffer[0] = [0.0; BUFFER_SIZE];
                //}
                //let _ = task_completion_senders[0].send(v);
                create_buffer = false;
                buffer_progress = 0;

                // If we reset the Audio Decoder, everything is reset here
                if clearing_loops == 1 {
                    audio_emitters_map.clear();
                    all_audio_samples.clear();
                    all_audio_decoders.clear();
                    all_audio_decoders_lookups.clear();
                    all_current_decoded_audio_samples.clear();
                    all_reverb_buffers.clear();
                    all_delay_buffers.clear();
                    all_fft_buffers.clear();
                    all_filter_buffers.clear();
                    all_oscillation_times.clear();
                    all_hrtf_buffers.clear();
                    all_frequency_attenuation_buffers.clear();
                    feedback_statuses.clear();
                    
                    bus_reverb_buffers.clear();
                    bus_delay_buffers.clear();
                    bus_fft_buffers.clear();
                    bus_filter_buffers.clear();
                    bus_oscillation_times.clear();
                    
                    let master_bus = audio_bus_map.remove_entry(&0);
                    audio_bus_map.clear();
                    if let Some((index, bus)) = master_bus {
                        audio_bus_map.insert(index, bus);
                        bus_oscillation_times.insert(index, Vec::new());
                        bus_reverb_buffers.insert(index, Vec::new());
                        bus_delay_buffers.insert(index, Vec::new());
                        bus_fft_buffers.insert(index, Vec::new());
                        let filter_buffer_vec: Vec<[f32; 6]> = Default::default();
                        bus_filter_buffers.insert(index, filter_buffer_vec);
                    }

                    audio_emitters_map.resize(MAX_EMITTERS, (
                        -1, AudioEmitterInfo::default(),
                        Vec3::ZERO, Vec3::ZERO,
                        0.0, 0.0, 0.0,
                        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                        0.0, 0, false
                    ));
                    all_audio_samples.resize(MAX_EMITTERS, (Vec::new(), 0, 0));
                    all_current_decoded_audio_samples.resize(MAX_EMITTERS, Vec::new());
                    all_audio_decoders_lookups.resize(MAX_EMITTERS, 0);
                    all_reverb_buffers.resize(MAX_EMITTERS, Vec::new());
                    all_delay_buffers.resize(MAX_EMITTERS, Vec::new());
                    all_fft_buffers.resize(MAX_EMITTERS, Vec::new());
                    all_filter_buffers.resize(MAX_EMITTERS, Vec::new());
                    all_oscillation_times.resize(MAX_EMITTERS, Vec::new());
                    all_hrtf_buffers.resize(MAX_EMITTERS, [0.0; 2]);
                    all_frequency_attenuation_buffers.resize(MAX_EMITTERS, [0.0; 2]);
                    feedback_statuses.resize(MAX_EMITTERS, (false, false, 0.0));

                    feedback_statuses_count = 0;
                    feedback_statuses_updated = 0;

                    playing_toggle.clear();
                    play_position_changed.clear();
                    play_new_position.clear();
                    playing_toggle.resize(MAX_EMITTERS, 0);
                    play_position_changed.resize(MAX_EMITTERS, 0);
                    play_new_position.resize(MAX_EMITTERS, 0.0);

                    prioritized_emitters.clear();
                    emitter_current_priority_rank.clear();
                    raw_sample_volumes.clear();
                    prioritized_emitters.resize(MAX_EMITTERS, 0);
                    emitter_current_priority_rank.resize(MAX_EMITTERS, 0);
                    raw_sample_volumes.resize(MAX_EMITTERS, 0.0);

                    sorted_emitter_signals.clear();
                    sorted_emitter_priority_levels.clear();

                    total_emitters = 0;
                    total_samples = 0;
                    reorder_priority_levels = 0;
                    reorder_prioritized_emitters_countdown = 0;
                    update_bus_hierarchy = false;
                    deepest_bus_hierarchy_level = 0;
                    emitter_channel = 0;
                    current_non_real_voice_emitter = 0.0;
                }

                
                // Send an empty buffer when fully reseting
                if clearing_loops > 0 {
                    let _ = task_completion_senders.send([0.0; BUFFER_SIZE]);
                    clearing_loops += 1;
                    if clearing_loops >= 2 {
                        clearing_loops = 0;
                    }
                }
                
            }

        }
    }
}

// Old Code for reverb
// This isn't used because it is inefficient but it is still here to show what it used to look like.
/*fn reverb_all (
    delay_buffer : &mut Vec<Vec<f32>>,
    reverb_buffer : &mut Vec<Vec<f32>>,
    in_buffer : &[f32; BUFFER_SIZE]
) -> [f32; BUFFER_SIZE]
{

    let mut result_buffer = [0.0 as f32; BUFFER_SIZE];
    for x in in_buffer.iter().enumerate() {

        if x.0 >= (BUFFER_SIZE / 4) {
            break;
        }

        let reverb_volume = 0.75;
        let original_volume = 0.25;
        let fade = 0.7;
        let delay_buffer_index = 0;
        let reverb_buffer_index = 0;
        let mut result = *x.1;

        if delay_buffer[delay_buffer_index].len() > (44100 * 5 * 2 as u32) as usize {
            delay_buffer[delay_buffer_index].drain(0..88200);
        }
        delay_buffer[delay_buffer_index].push(*x.1);

        let pre_verb = result;

        let mut delay_offset: usize;
        let output_volume: f32 = fade;
        let mut cutoff_frequency: f32;
        for next_index in 0..30 {

            delay_offset = match next_index {
                0 => 37039,
                1 => 35899,
                2 => 33997,
                3 => 33997,
                4 => 31121,
                5 => 29401,
                6 => 27277,
                7 => 25999,
                8 => 24943,
                9 => 23131,
                10 => 21107,
                11 => 19577,
                12 => 18701,
                13 => 17333,
                14 => 15511,
                15 => 14759,
                16 => 13331,
                17 => 12539,
                18 => 11003,
                19 => 10099,
                20 => 8431,
                21 => 7507,
                22 => 5801,
                23 => 4831,
                24 => 3697,
                25 => 1901,
                26 => 1049,
                27 => 911,
                28 => 433,
                29 => 227,
                _ => 1111,
            };
            delay_offset *= 7;

            cutoff_frequency = match next_index {
                0 => 3000.0,
                1 => 2900.0,
                2 => 2800.0,
                3 => 2700.0,
                4 => 2600.0,
                5 => 2500.0,
                6 => 2400.0,
                7 => 2300.0,
                8 => 2200.0,
                9 => 2100.0,
                10 => 2000.0,
                11 => 1900.0,
                12 => 1800.0,
                13 => 1700.0,
                14 => 1600.0,
                15 => 650.0,
                16 => 1500.0,
                17 => 1400.0,
                18 => 1300.0,
                19 => 1200.0,
                20 => 1100.0,
                21 => 1000.0,
                22 => 1000.0,
                23 => 1000.0,
                24 => 1000.0,
                25 => 1000.0,
                26 => 1000.0,
                27 => 1000.0,
                28 => 1000.0,
                29 => 1000.0,
                _ => 5000.0,
            };

            let mut feed_back = 0.0;
            if reverb_buffer[reverb_buffer_index].len() > 0 {
                feed_back += reverb_buffer[reverb_buffer_index][0];
            }
            else {
                reverb_buffer[reverb_buffer_index].push(0.0);
                reverb_buffer[reverb_buffer_index].push(0.0);
                reverb_buffer[reverb_buffer_index].push(0.0);
            }
            feed_back += result;
            let feed_forward = feed_back * output_volume;
            let mut tap_out = 0.0;
            if((delay_buffer[delay_buffer_index].len() as i32 - 1)) - (delay_offset as i32) > 0 {

                let mut a = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - delay_offset];
                let mut b = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.9) as usize];
                let mut c = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.3) as usize];
                let mut d = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.1) as usize];
                let mut e = a * 1.0 + b * 1.0 + c * 1.0 + d * 1.0;
                let mut f = a * -1.0 + b * -1.0 + c * -1.0 + d * -1.0;
                let mut g = a * -1.0 + b * 1.0 + c * -1.0 + d * 1.0;
                let mut h = a * 1.0 + b * -1.0 + c * 1.0 + d * -1.0;
                tap_out = (e + f + g + h) / 4.0;
                a = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.89) as usize];
                b = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.29) as usize];
                c = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.11) as usize];
                d = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.07) as usize];
                e = a * 1.0 + b * 1.0 + c * 1.0 + d * 1.0;
                f = a * -1.0 + b * -1.0 + c * -1.0 + d * -1.0;
                g = a * -1.0 + b * 1.0 + c * -1.0 + d * 1.0;
                h = a * 1.0 + b * -1.0 + c * 1.0 + d * -1.0;
                tap_out += (e * -1.0 + f + g * -1.0 + h) / 4.0;
                a = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.97) as usize];
                b = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.71) as usize];
                c = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.55) as usize];
                d = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.13) as usize];
                e = a * 1.0 + b * 1.0 + c * 1.0 + d * 1.0;
                f = a * -1.0 + b * -1.0 + c * -1.0 + d * -1.0;
                g = a * -1.0 + b * 1.0 + c * -1.0 + d * 1.0;
                h = a * 1.0 + b * -1.0 + c * 1.0 + d * -1.0;
                tap_out += (e + f * -1.0 + g + h * -1.0) / 4.0;
                a = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.69) as usize];
                b = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.51) as usize];
                c = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.43) as usize];
                d = delay_buffer[delay_buffer_index][(delay_buffer[delay_buffer_index].len() - 1) - (delay_offset as f32 * 0.33) as usize];
                e = a * 1.0 + b * 1.0 + c * 1.0 + d * 1.0;
                f = a * -1.0 + b * -1.0 + c * -1.0 + d * -1.0;
                g = a * -1.0 + b * 1.0 + c * -1.0 + d * 1.0;
                h = a * 1.0 + b * -1.0 + c * 1.0 + d * -1.0;
                tap_out += (e * -1.0 + f + g + h * -1.0) / 4.0;
                
                reverb_buffer[reverb_buffer_index][0] = (tap_out * output_volume) * (-1.0 * output_volume);
            }
            let final_output = tap_out + feed_forward;

            let pi = 3.14159265359;
            //let cutoff_frequency : f32 = 650.0;
            let tan = f32::tan(pi * cutoff_frequency / 44100.0);
            let a1 = (tan - 1.0) / (tan + 1.0);

            //for c in (0..2) {
                //for n in (0..1024) {
            let mut c = 0;
            if x.0 % 2 == 0 {
                c = 1;
            }
            c += 1;
            let input_sample = final_output;
            let allpass_sample = a1 * input_sample + reverb_buffer[reverb_buffer_index][c];
            reverb_buffer[reverb_buffer_index][c] = input_sample - a1 * allpass_sample;

            let filter_output = 0.5 * (input_sample + allpass_sample);
            result = filter_output;

            //result = final_output;

        }

        result_buffer[x.0] = result * reverb_volume + pre_verb * original_volume;
    }

    result_buffer
}*/