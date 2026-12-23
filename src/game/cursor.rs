use bevy::prelude::*;
use bevy::window::{CursorGrabMode, CursorOptions};

pub struct CursorPlugin;

impl Plugin for CursorPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Cursor>();
        app.add_systems(Startup, init_cursor_properties);
        app.add_systems(Update, update_cursor_locking);
    }
}

#[derive(Resource, Default)]
pub struct Cursor{
    locked : bool
}

impl Cursor{
    pub fn invert_lock(&mut self,  window: &mut Window, cursor : &mut CursorOptions) {
        self.locked = !self.locked;
        cursor.visible = !self.locked;
        if self.locked{
            let wh = window.height();
            let ww = window.width();
            window.set_cursor_position(Some(Vec2::new(wh/2.0, ww/2.0)));
            cursor.grab_mode = CursorGrabMode::Locked;
        }
        else{
            cursor.grab_mode = CursorGrabMode::None;
        }
    }
}

pub fn init_cursor_properties(
    mut window: Single<&mut Window>,
    mut cursor_ops: Single<&mut CursorOptions>,
    mut cursor : ResMut<Cursor>
) {
    cursor.invert_lock(&mut window, &mut cursor_ops);
}

pub fn update_cursor_locking(
    keys : Res<ButtonInput<KeyCode>>,
    mut window: Single<&mut Window>,
    mut cursor_ops: Single<&mut CursorOptions>,
    mut cursor : ResMut<Cursor>
) {
    if keys.just_pressed(KeyCode::Escape){
        cursor.invert_lock(&mut window, &mut cursor_ops);
    }
}