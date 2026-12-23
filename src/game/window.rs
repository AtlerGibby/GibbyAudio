use bevy::{prelude::*, window::{PrimaryWindow, WindowMode, WindowResolution}};
use crate::game::cursor::CursorPlugin;

pub struct WindowSettingsPlugin;

impl Plugin for WindowSettingsPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(CursorPlugin);
        app.add_systems(PreStartup, init_window);
        
    }
}

fn init_window(mut window_query : Query<&mut Window, With<PrimaryWindow>>) {
    if let Ok(mut window) = window_query.single_mut() {
        window.resolution = WindowResolution::new(720, 720);
        window.mode = WindowMode::Windowed;
    }
}