use bevy::{audio::{AddAudioSource, Source}, math::{FloatPow, ops::{powf}}, prelude::*, reflect::TypePath};
use std::time::Duration;
use std::sync::{Arc,Mutex};
use std::num::NonZero;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
//use symphonia::core::conv::IntoSample;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::audio::{
    //AudioBuffer, 
    //AudioBufferRef, 
    Channels, 
    SampleBuffer};
//use symphonia::core::sample::Sample;
use crossbeam_channel::{Receiver, Sender};

use crate::game::camera_controller::CameraController;


#[derive(Component)]
pub struct DecodedAudioPlayer;

#[derive(Resource, Default)]
pub struct SpatialAudioResource {
    left_sender: Option<Sender<f32>>,
    right_sender: Option<Sender<f32>>,
}


// This struct usually contains the data for the audio being played.
// This is where data read from an audio file would be stored, for example.
// This allows the type to be registered as an asset.
#[derive(Asset, TypePath)]
struct DecodedAudio {
    data: Vec<f32>,
    channel_count : u8,
    sample_rate : u32,
    left_receiver : Receiver<f32>, //Arc<Mutex<f32>>,
    right_receiver : Receiver<f32> //Arc<Mutex<f32>>
}

// Older Code that used Arc<Mutex>> to send data across threads
/*impl DecodedAudio {
    pub fn spatialize(&mut self, source : Vec3, listener : Vec3, listener_right : Vec3){
        let mut left_value = self.left_strength.lock().unwrap(); // Lock the mutex to get mutable access
        *left_value = 1.0 / (source.distance(listener) / 5.0).max(1.0).squared();//1.0 - (source.distance(listener) / 20.0);
        if (*left_value) < 0.0{
            *left_value = 0.0;
        }
        (*left_value) *= (listener_right.dot((source - listener).normalize()) + 1.0) / 2.0;
        let mut right_value = self.right_strength.lock().unwrap(); // Lock the mutex to get mutable access
        *right_value = 1.0 / (source.distance(listener) / 5.0).max(1.0).squared();//1.0 - (source.distance(listener) / 20.0);
        if (*right_value) < 0.0{
            *right_value = 0.0;
        }
        (*right_value) *= ((listener_right* -1.0).dot((source - listener).normalize()) + 1.0) / 2.0;

        //println!("L-Volume: {}, R-Volume: {}", left_value, right_value);
        //self.left_strength = source.distance(listener.translation);
        //self.right_strength = source.distance(listener.translation);
    }
}*/

// This decoder is responsible for playing the audio,
// and so stores data about the audio being played.
struct CustomDecoder {
    data: Vec<f32>,
    // how far along one period the wave is (between 0 and data.len())
    current_progress: f64,
    current_channel: i32,
    // how much we move along the period every frame
    progress_per_frame: f64,
    channel_count: u8,
    sample_rate: u32,
    reverb: bool,
    left_strength : f32,
    right_strength : f32,
    left_receiver : Receiver<f32>, //Arc<Mutex<f32>>,
    right_receiver : Receiver<f32> //Arc<Mutex<f32>>
}

impl CustomDecoder {
    fn new(data: Vec<f32>, channel_count : u8, sample_rate : u32, 
        //left_strength : Arc<Mutex<f32>>, right_strength : Arc<Mutex<f32>>
        left_receiver : Receiver<f32>, right_receiver : Receiver<f32>
        ) -> Self {
        //let data_length_in_seconds : f32 = ((data.len() as f32)/(channel_count as f32))/(sample_rate as f32);
        //let data_length_in_seconds : f32 = (data.len() as f32)/(sample_rate as f32);
        CustomDecoder {
            data: data,
            current_progress: 0.0,
            current_channel: 1,
            progress_per_frame: 1.0,//(1.0 / data_length_in_seconds) / sample_rate as f32,
            channel_count: channel_count,
            sample_rate: sample_rate,
            reverb: false,
            left_receiver: left_receiver.clone(),
            right_receiver: right_receiver.clone(),
            left_strength: 0.0, //Arc::clone(&left_strength),
            right_strength: 0.0, //Arc::clone(&right_strength)
        }
    }
}

// `Source` is what allows the audio source to be played by bevy.
// This trait provides information on the audio.
impl Source for CustomDecoder {
    fn current_span_len(&self) -> Option<usize> {
        //Some((1.0 - (self.data.len() as f32 * self.current_progress)) as usize)
        //Some((self.data.len() as f64 - self.current_progress) as usize)
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(self.channel_count as u16).unwrap()
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(self.sample_rate).unwrap()
    }

    fn total_duration(&self) -> Option<Duration> {
        //Some(Duration::from_secs((((self.data.len() as f32))/(self.sample_rate as f32))as u64))
        //Some(Duration::from_secs((((self.data.len() as f32)/(self.channel_count as f32))/(self.sample_rate as f32))as u64))
        None
    }
}

// The decoder must implement iterator so that it can implement `Decodable`.
impl Iterator for CustomDecoder {
    type Item = f32;

    fn next(&mut self) -> Option<Self::Item> {

        for msg in self.left_receiver.try_iter() {
            self.left_strength = msg;
        }

        for msg in self.right_receiver.try_iter() {
            self.right_strength = msg;
        }

        //println!("L: {:?}, R: {:?}", self.left_strength, self.right_strength);

        self.current_progress += self.progress_per_frame;
        // we loop back round to 0 to avoid floating point inaccuracies (Makes it loopable)
        self.current_progress %= (self.data.len()-1) as f64;
        self.current_channel += 1;
        if self.current_channel > 1{
            self.current_channel = 0;
        }
        let index = self.current_progress as usize;
        let mut sample: usize; // = 0;
        let mut result: f32 = 0.0;
        if (index % 2 == 0 && self.current_channel == 0) || (index % 2 == 1 && self.current_channel == 1) {
            sample = index ;
        }
        else if index + 1 >= self.data.len() {
            return Some(0.0);
        }
        else{
            if index % 2 == 0 {
                sample = index;
            }
            else{
                sample = index + 1;
            }
        }

        if self.reverb{
            let mut accumulate = 0;
            result += self.data[sample]/2.0;
            for i in 0..14{
                accumulate += 32768 / powf(1.25, i as f32) as usize;
                if(sample as i32) - (accumulate as i32) > 0 {
                    result += self.data[sample - accumulate] / ((i as i32 + 1) * 2) as f32;
                }
            }
        }
        else{
            result = self.data[sample];
        }
        result *= 2.0;
        

        if index % 2 == 0 {
            //let left_value = self.left_strength.lock().unwrap(); // Lock the mutex to get mutable access
            Some(result * self.left_strength)
        }
        else{
            //let right_value = self.right_strength.lock().unwrap(); // Lock the mutex to get mutable access
            Some(result * self.right_strength)
        }
        
    }
}

// Finally `Decodable` can be implemented for our `DecodableAudio`.
impl Decodable for DecodedAudio {
    type Decoder = CustomDecoder;
    //type DecoderItem =  <CustomDecoder as Iterator>::Item;

    fn decoder(&self) -> Self::Decoder {
        CustomDecoder::new(self.data.clone(), self.channel_count, self.sample_rate,
        self.left_receiver.clone(), self.right_receiver.clone())
        //Arc::clone(&self.left_strength), Arc::clone(&self.right_strength))

    }
}

/// A prototype of the Gibby Audio Plugin. Demonstates using the symphonia crate to read audio samples
/// from a file and playing them through a Bevy Decodable. Lower the Master Bus volume to 0 in Gibby Audio to
/// hear this plugin on its own.
pub struct SymphoniaDecoderPlugin;

impl Plugin for SymphoniaDecoderPlugin {
    fn build(&self, app: &mut App) {
        app.add_audio_source::<DecodedAudio>();
        app.init_resource::<SpatialAudioResource>();
        app.add_systems(Startup, setup);
        app.add_systems(Update, spatialize_audio);
    }
}

fn spatialize_audio(
    mut assets : ResMut<Assets<DecodedAudio>>,
    camera_query : Query<&GlobalTransform, With<CameraController>>,
    ball_query : Query<&Transform, With<DecodedAudioPlayer>>,
    mut spatial: ResMut<SpatialAudioResource>,
){
    if let Ok(cam_transform) = camera_query.single() {
        if let Ok(ball_transform) = ball_query.single() {

            let mut left_value: f32;
            let listener = cam_transform.translation();
            let listener_right = cam_transform.right().as_vec3();
            let source = ball_transform.translation;

            left_value = 1.0 / (source.distance(listener) / 5.0).max(1.0).squared();//1.0 - (source.distance(listener) / 20.0);
            if left_value < 0.0{
                left_value = 0.0;
            }
            left_value *= ((listener_right * -1.0).dot((source - listener).normalize()) + 1.0) / 2.0;
            let mut right_value: f32;
            right_value = 1.0 / (source.distance(listener) / 5.0).max(1.0).squared();//1.0 - (source.distance(listener) / 20.0);
            if right_value < 0.0{
                right_value = 0.0;
            }
            right_value *= ((listener_right * 1.0).dot((source - listener).normalize()) + 1.0) / 2.0;
            if let Some(sender) = &spatial.left_sender{
                let _ = sender.send(left_value);
            }
            if let Some(sender) = &spatial.right_sender{
                let _ = sender.send(right_value);
            }
            
        }
    }
}

fn setup(mut assets : ResMut<Assets<DecodedAudio>>, 
    mut spatial: ResMut<SpatialAudioResource>, 
    mut commands: Commands
){
    // Open the media source.
    let src = std::fs::File::open("assets/NothingMoreToSay.wav").expect("failed to open media");

    // Create the media source stream.
    let mss = MediaSourceStream::new(Box::new(src), Default::default());

    // Create a probe hint using the file's extension. [Optional]
    let mut hint = Hint::new();
    hint.with_extension("wav");

    // Use the default options for metadata and format readers.
    let meta_opts: MetadataOptions = Default::default();
    let fmt_opts: FormatOptions = Default::default();

    // Probe the media source.
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &fmt_opts, &meta_opts)
        .expect("unsupported format");

    // Get the instantiated format reader.
    let mut format = probed.format;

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

    let mut my_vec : Vec<f32> = Default::default();
    let mut loops : i32 = 0;
    let mut channel_count : u8 = 0;
    let mut sample_rate : u32 = 0;

    // The decode loop.
    //for i in 0..50{ 
    loop {
        // Get the next packet from the media format.
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::ResetRequired) => {
                // The track list has been changed. Re-examine it and create a new set of decoders,
                // then restart the decode loop. This is an advanced feature and it is not
                // unreasonable to consider this "the end." As of v0.5.0, the only usage of this is
                // for chained OGG physical streams.

                println!("RESET");
                break;

                //unimplemented!();
            }
            Err(_err) => {
                // A unrecoverable error occurred, halt decoding.

                println!("PANIC");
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

        if loops < 10 {
            println!("loop: {}, timestamp: {}, duration: {}, my_vec progress: {}", loops, packet.ts, packet.dur, my_vec.len());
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
                    // let mut my_buffer : AudioBuffer<f32>;
                    // _decoded.convert(&mut my_buffer);
                    //let my_buffer = _decoded.make_equivalent::<f32>();
                    let mut my_samples : SampleBuffer<f32> = SampleBuffer::new(_decoded.capacity() as u64, *_decoded.spec());
                    my_samples.copy_interleaved_ref(_decoded);
                    //let mut my_samples_vec : Vec<f32> = Default::default();
                    //my_samples_vec.resize(my_samples.len(), f32::MID);
                    let my_slice = my_samples.samples();
                    my_vec.extend_from_slice(my_slice);
                    //for data in my_slice{
                    //    my_vec.push(*data);
                    //}
                }
                //for &sample in buf.plane_by_position(Position::FRONT_LEFT).expect("a left channel") {
                //    // Do something with each audio `sample`.
                //}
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
        //println!("NOSE");
        //println!("{:?}", my_vec);
        loops += 1;
    }

    println!("Sample Count: {}, Channel Count: {}, Sample Rate: {}, Estimated Audio File Lenght: {}",
        my_vec.len(), channel_count, sample_rate, ((my_vec.len() as f32)/(channel_count as f32))/(sample_rate as f32));
    
    //decoded_samples.data = my_vec;
    //decoded_samples.channel_count = channel_count;
    //decoded_samples.sample_rate = sample_rate;

    let mut my_vec_2 : Vec<f32> = Default::default();
    let mut current : i32 = 0;
    for thing in my_vec.iter(){
        if current % 2 == 0{
            my_vec_2.push(*thing);
        }
        current += 1;
    }

    let (left_sender, left_receiver) = crossbeam_channel::bounded(1);
    let (right_sender, right_receiver) = crossbeam_channel::bounded(1);

    spatial.left_sender = Some(left_sender);
    spatial.right_sender = Some(right_sender);

    // add a `DecodedAudio` to the asset server so that it can be played
    let audio_handle = assets.add(DecodedAudio {
        //data: my_vec_2,
        //channel_count: 1,
        data: my_vec.clone(),
        channel_count: channel_count,
        sample_rate: sample_rate,
        left_receiver: left_receiver,//Arc::new(Mutex::new(1.0)),
        right_receiver: right_receiver,//Arc::new(Mutex::new(1.0))
    });
    commands.spawn(AudioPlayer(audio_handle));

}