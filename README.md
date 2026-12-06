# Gibby Audio
Gibby Audio is an audio engine built inside Bevy 0.20, using the default `bevy_audio` crate for playing sounds and 
the `symphonia` crate for decoding audio files. This project exists more as a learning resource for those
getting into audio programming, but if you want a more official audio solution for your Bevy project, I will point you to 
[bevy_seedling](https://github.com/corvusprudens/bevy_seedling). This project has not been tested on mobile or on the web.

## Getting Started

* Clone this repository
* `cargo run` in the project directory

## Usage Examples

Spawn an entity with a Transform and AudioEmitter componenets:
```rust
fn setup(
    mut gibby_resources: ResMut<gibby_audio::GibbyAudioResources>,
    mut commands: Commands,
) {
    let example_entity = commands
        .spawn(Transform::IDENTITY)
        .insert(gibby_audio::AudioEmitter{
            audio_processor: 0, // 0, 1, 2, or 3 with 4 audio processors
            info: gibby_audio::new_audio_emitter_info(
            &mut gibby_resources, 
            player_audio_processor,
            "example".to_string(), // audio file name
            "wav".to_string(), // audio file extension
            0.0, // start time
            false, // play on awake
            false, // loopable
            true), // realtime decoding
            update: false 
        }).id();
}
```
Spawn an AudioBus with some reverb:
```rust
let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
effects_vec.push(gibby_audio::AudioEffect::Reverb { 
    fade: 0.9, 
    comb_filter_feedback: 0.85, 
    all_pass_feedback: 0.5, 
    wet: 1.0, 
    dry: 0.25 });
gibby_audio::new_audio_bus(&mut gibby_resources, &mut commands,
    0, // audio_processor: 0, 1, 2, or 3 with 4 audio processors
    1, // id, by default 0 is already used by the master bus. You have to manually tack what ids you use
    0, // send_id: we send the output of this bus to the master bus
    1.0, // volume
    gibby_audio::AudioBusOutputType::LR, // The output type is stereo
    effects_vec); // we can pass in the effects used by the bus here
```

Spawn a ReverbZone using the AudioBus above:
```rust
commands
    .spawn(gibby_audio::ReverbZone{
        inner_radius: 5.0,
        outer_radius: 20.0,
        reverb_bus: 1,
        non_reverb_bus: 0
    })
    .insert(Transform::IDENTITY);
```

## Features
* 3D spatialization and manual panning options
* Limit number of AudioEmitters that can play at ounce and set priority level per emitter
* *Simplified* HRTF (not true HRTF)
* Plays audio at 44100 hz and can convert 44800 hz audio files
* Supports 7.1, 5.1, 3.1, and Stereo
* Split audio processing across multiple threads
* Doppler
* High Frequency Distance Attenuation
* Modulate pitch / playback speed
* Many Audio Effects that can be applied per emitter
* AudioBusses for routing audio and applying audio effects
* Sample interpolation options

## Project Structure

```text
GibbyAudio/
├── assets/
│   └── All of your Audio Files
├── src/
│   ├── game/
│   │   ├── gibby_audio/
│   │   │   └── gibby_audio_processor.rs
│   │   ├── camera_controller.rs
│   │   ├── character_controller.rs
│   │   ├── cursor.rs
│   │   ├── gibby_audio.rs
│   │   ├── sine_decodable.rs
│   │   ├── symphonia_decoder.rs
│   │   └── window.rs
│   ├── game.rs
│   └── main.rs
├── .gitignore
├── Cargo.lock
├── Cargo.toml
├── LICENCE
└── README.md
```
* **gibby_audio_processor**: Contains the audio processor code. This is run on its own thread and communicates through `crossbeam`.
* **camera_controller**: Handles controlling the camera.
* **character_controller**: Handle player movement and playing footstep, jumping, and landing sounds.
* **cursor**: Locks and hides the cursor when playing.
* **gibby_audio**: Contains the main plugin for the Gibby Audio Engine.
* **sine_decodable (Optional)**: The bevy decodable example, modified to play a sine wave through specific speakers.
* **symphonia_decoder (Optional)**: A prototype version of gibby_audio.
* **window**: Sets the default window size. Adds the cursor plugin.
* **game**: Adds most of the above listed plugins for the game.
* **main**: Set up a level and demonstrates using Gibby Audio in a game.

## Gibby Audio Systems

### setup()
Spawns the GibbyAudio asset and creates an AudioPlayer using it. Initializes our crossbeam channels to communicate with our audio processors. We give the receivers to the audio processor when we spawn it and the senders to the GibbyAudioResource, which is a persistent resource we can use to send info to our audio processors. New audio processors will start with 1 AudioBus with an ID of 0, making it the master bus. We also initialize 2 vectors per audio processor, that we use to store a list of AudioEmitters and AudioSamples connected to that audio processor for the sake of keeping track. We use 1 AudioDecoder per AudioEmitter, so its ok to have duplicate AudioDecoders and we don't need to track it.
### connect_audio_resources_and_emitters()
Initially, an AudioEmitter doesn't have a Resource ID, which is used to find the resource it plays. Here, AudioEmitters are connected to AudioSamples and AudioDecoders, by using the resouce name to get the ID. We only update resources if the 'update_emitter_audio_resources' bool is set to true, not every frame. This is where AudioDecoders and AudioSamples get sent to appropriate audio processors if there are AudioEmitters that need them.
### connect_busses_to_processors()
On AudioBus creation, we put the bus's AudioBusInfo and the ID of the audio processor we want to send it to, to 'new_audio_bus_queue'. Here we go through that queue and send those AudioBusses to audio processors.
### update_audio_listener_position()
Sends the Camera Controller's transform position, up vector, right vector, and forward vector to all audio processors.
### process_audio_updates()
Updates the AudioEmitterInfo and AudioBusInfo on all audio processors. When we update the info on an AudioEmitter or AudioBus component, we can mark the update bool on those components. Audio processors store a separate copy of that info, so they are not immediately changed when we change them on the component. AudioEmitterInfo and AudioBusInfo are cloned and sent to the audio processors where we can apply the changes.
### process_audio_positions()
Sends AudioEmitter positions to audio processors whenever the Transform component changes.
### process_audio_feedback()
Recieves the 'is_playing' and 'play_position' info from audio processors: the only info in AudioEmitters that processors actually change. AudioEmitterInfo on the AudioEmitter component, doesn't get updated automatically when audio processors finish playing or progress the play position. Instead, we send that information back to AudioEmitters and it is updated every frame.
### process_reverb_zones()
Finds the nearest ReverbZone to an AudioEmitter and sets the 'send_levels' according to the distance from the center of the ReverbZone and according to the settings used in the ReverbZone. We assume a second AudioBus is set and the IDs for the 'non_reverb_bus' and 'reverb_bus', set in the ReverbZone, are valid. 

### reset_audio_resources()
Initially, 'reset_audio_processors' is set to **ResetAudioState::NoReset**. The reset state can also be:
* **ResetFull**: Resets Audio processors, clearing everything from them including all emitters, busses, and resources. All AudioEmitter componenets get removed as well. Useful for when loading another level for example.
* **PartialResetAndRestore**: Only remove emitters and resources from audio processors. After reording emitters and resources, we restore them to the audio processors. Audio busses are preserved. This is probably the most usefull reset state that interrupts the least.
* **ResetAndRestore**: Resets Audio processors, clearing everything from them including all emitters, busses, and resources. After reordering emitters and resources, we restore them to the audio processors. Useful if you want to get rid of all extra audio busses but otherwise is similar to 'PartialResetAndRestore'.

Audio processors hold a limited number of AudioEmitters, AudioSamples, and AudioDecoders. We use IDs to find these resources and we use that ID as an index in a vector. Those vectors have fixed sizes, limiting the number of AudioEmitters, AudioSamples, and AudioDecoders on an audio prcessor. You can pool and reuse these audio resources, but it may become necessary to clear unused data and memory. For example, if you have a limit of 128 emitters and you need to spawn a 129th emitter, and you know that the first 99 emitters were deleted, a simple solution would be to reorder the IDs so the existing emitters would have ID's ranging from 0 to 28, and the 129th emitter would have an ID of 29. Now all emitters comfortably fit and you don't index outside the vector's limit.

When we reset an audio processor, we delete all existing AudioEmitterInfo, AudioSamples, and AudioDecoders on the audio processor, reorder the info, and send back the reordered AudioEmitters, AudioSamples, and AudioDecoders. This mostly doesn't affect AudioSamples, since we only really need one copy per audio processor, and it can be used by many AudioEmitters. However, if no AudioEmitters use those AudioSamples, it will be removed.

### removed_audio_emitter()
Remove an AudioEmitter from the audio processor when we detect that an AudioEmitter Component is being deleted.
### removed_audio_bus()
Remove an AudioBus from the audio processor when we detect that an AudioBus Component is being deleted.

### begin_audio_processing()
One of the first things we do is connect our audio processors to the MasterDecoder by giving the 'task_request' senders and 'task_completion' receivers to the MasterDecoder. Next, we look through all AudioEmitters and see if they have been added to an audio processor yet. If they haven't then we know its a new AudioEmitter that needs to be sent to an audio processor.

### new_audio_emitter_info()
Builds a new AudioEmitterInfo for an AudioEmitter. Validates whether an audio file being used exitsts, sets the ID of the emitter using 'next_audio_emitter_id', and adds the new resource to 'new_audio_decoders_queue' or to 'new_audio_samples_queue' based on whether you set realtime_decoding to be true. Also increments 'next_audio_emitter_id' by 1 and sets 'update_emitter_audio_resources' to true. 'new_audio_decoders_queue' / 'new_audio_samples_queue' are used in 'connect_audio_resources_and_emitters' to send those audio resources to audio processors.

## AudioSamples and AudioDecoders
AudioSamples hold a pre-decoded vector of audio samples in memory, so we don't have to worry about the performance of decoding audio but the tradeoff is it uses more memory. Since everything is in memory, multiple AudioEmitters can share a single AudioSamples vector. AudioDecoders are used per AudioEmitter, and are decoded to get more samples as the audio resource is played. We remove older samples as we play, keeping a small vector of audio samples. With compressed audio, this saves on memory. This is useful for longer audio files where storing the whole undecoded file in memory would be expensive.

## Audio Processor Communication

* **task_request/completion**: [Master Decoder] ──Requests Buffer──> [Audio Processor] ──Buffer of Audio Samples──> [Master Decoder]

* **emitter_feedback**: [Audio Processor] ──is_playing / play_position──> [gibby_audio (Audio Emitters)]

* **reset_receiver**: [gibby_audio] ──Reset Request──> [Audio Processor]

* **emitter_update**: [gibby_audio] ──Audio Emitter Info──> [Audio Processor]

* **emitter_add**: [gibby_audio] ──Audio Emitter Info──> [Audio Processor]

* **emitter_remove**: [gibby_audio] ──Audio Emitter ID──> [Audio Processor]

* **bus_update**: [gibby_audio] ──Audio Bus Info──> [Audio Processor]

* **bus_add**: [gibby_audio] ──Audio Bus Info──> [Audio Processor]

* **bus_remove**: [gibby_audio] ──Audio Bus ID──> [Audio Processor]

* **emitter_position**: [gibby_audio (Audio Emitters)] ──Transform──> [Audio Processor]

* **listener_position**: [gibby_audio (Camera Controller)] ──Transform──> [Audio Processor]

* **new_audio_asset**: [gibby_audio] ──(ID, Vec of Samples, Channel Count, Playback Rate)──> [Audio Processor]

* **new_audio_decoder**: [gibby_audio] ──(ID, Optional Audio Decoder)──> [Audio Processor]

## How The Audio Processor Works

### Set Buffers
The Audio Processor runs on its own thread independent of the gameplay loop. In the beginning, we create buffers for reverb buffers, delay buffers, Fast Fourier Transform buffers, filter effect buffers, oscillation time buffers, AudioDecoders, and AudioSamples. We create these buffers for AudioEmitter effects and AudioBus effects. We also create buffers for those emitters and busses. We set the size of those buffers with the constants: 'MAX_EMITTERS', 'MAX_SAMPLES', and 'MAX_DECODERS' which are all set to 128 by default.
### Recieve Updates and Notifications
In the main loop of the audio processor, we 'try_iter()' through all of its crossbeam channel receivers. The 'task_request' receiver notifies the audio processor when the MasterDecoder is asking for a buffer. The 'reset_receiver' notifies the audio processor when it is being reset. The emitter update, add, and remove receivers do exactly what their names imply and the same goes for the bus update, add, and remove receivers. The 'emitter_position' and 'listener_position' receivers get the transform data for all AudioEmitters and the Camera Controller. And finally, the 'new_audio_asset' and 'new_audio_decoder' receivers are for giving the audio processor AudioSamples and AudioDecoders.
### Update Bus Hierarchy
When an audio bus is updated, added, or removed, 'update_bus_hierarchy' is set to true. An AudioBusInfo has a 'hierarchy_level' field and we update all AudioBus hierarchy levels when 'update_bus_hierarchy' is true. AudioBusses that route into other busses will be processed first and so the 'hierarchy_level' determines when each bus gets processed. The Master bus / bus 0 gets processed last.
### Send Feedback to Emitters and Detremine AudioEmitter Priority
The 'task_request_receiver' sets the 'create_buffer' bool. Now we create a buffer for the MasterDecoder. The first thing we do is check if the master bus outputs stereo or surround. The 'emitter_feedback' sender sends back the current play statuses of all AudioEmitters back to gibby_audio. The 'reorder_prioritized_emitters_countdown' ticks down ounce every loop and after every 44100 loops, we set the priority level of all emitters in 'emitter_current_priority_rank'. If an AudioEmitter has a rank less than the constant: 'MAX_REAL_VOICES' (32 by default), it can play. The rank is determined by the emitter's ditsance to the listener * relative loudness of the audio samples * emitter's volume. The emitter's priority level can overrule this calculation. We also set the 'current_non_real_voice_emitter' and increment it every loop. This is an index of one emitter we update beyond the 'MAX_REAL_VOICES' limit. Otherwise, an AudioEmitter that began playing would just be paused if its rank was too high. When processing AudioEmitters, we skip any that aren't playing or have a rank that is too high for performance.
### Avoiding Clipping
An emitter that recently stopped playing, but had a delayed effect or reverb on has to wait until their effect buffers are fully empty before we stop playing. Otherwise, we could cut off the tail end of a reverb. Also, we fade out for 50 samples before completely stopping an AudioEmitter to avoid harsh clipping. Assuming we are still playing an emitter, we get the audio resource connected to the emitter using its ID. Before progressing the play position, we check to see if it was manually set and give the AudioEmitter 50 samples to fade out, change play position, and 50 samples to fade in. This is supposed to reduce harsh clipping.
### Realtime Decoding
When realtime decoding, we store the current audio samples in a vector called 'current_decoded_samples' and every time we progress past the first 64 samples, we drain the first 32 of them, meaning we never read much further beyond the first 64 indexes of 'current_decoded_samples' and we only read the first 32 indexes at the start. When the vector gets too small, we decode more samples.
### Audio Emitter Processing
Based on the emitter's progress, we get the 'floor()' of progress to get the last sample and we get the 'ceil()' of progress to get the next sample. We also check if we are at the end of the file so we can stop or loop. Stereo processing is an option for determining if we process both Left and Right channels of a stereo audio file. If false, we only process the left channel and reuse it for the right. Based on distance we can automatically turn off stereo processing. Ounce we have are samples, we progress the play position for the next loop based on pitch / playback speed, which is also affected by doppler. We lerp between the 'sample_ceil' and 'sample_floor' to get the resulting sample. This sample passes through the AudioEmitter's effects before we apply high frequency attenuation, spatial panning, HRTF, splitting the sound up for surround sound, and determining which AudioBusses to send the sample.
### Audio Bus Processing
AudioBusses allow us to apply affects to all AudioEmitters collectively. This is better for performance. Eventually, all audio should come out of the master bus and be added to the out_buffer. This buffer is sent to the MasterDecoder through the 'task_completion' sender and 'create_buffer' is set to false. The audio processor then waits to have the cycle repeat.


## Master Decoder
MasterDecoder implements Decodable to play audio samples. Buffers from audio processors are stored in the MasterDecoder's 'in_buffer's, while it processes its 'out_buffer's. There is an 'in_buffer' and 'out_buffer' for each audio processor. We iterate through all indexes of the 'out_buffer's and add together their results. Ounce all 'out_buffer's get used up, we clear them and copy the 'in_buffer's into them and clear the 'in_buffer's. When the 'in_buffer's are empty, the MasterDecoder will request for more buffers through 'task_request' senders for all audio processors.