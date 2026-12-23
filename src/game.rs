use bevy::prelude::*;

use window::WindowSettingsPlugin;
//use crate::game::sine_decodable::SineDecodablePlugin;
//use crate::game::symphonia_decoder::SymphoniaDecoderPlugin;
use crate::game::gibby_audio::GibbyAudioPlugin;

pub mod window;
pub mod cursor;
pub mod camera_controller;
pub mod character_controller;
//pub mod sine_decodable;
//pub mod symphonia_decoder;
pub mod gibby_audio;

pub struct GamePlugin;

impl Plugin for GamePlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(WindowSettingsPlugin);
        app.add_plugins(GibbyAudioPlugin);
        //app.add_plugins(SymphoniaDecoderPlugin);
        //app.add_plugins(SineDecodablePlugin);
        app.add_systems(Update, camera_controller::update_camera_controller);
        app.add_systems(FixedUpdate, character_controller::update_character_controller);
    }
}