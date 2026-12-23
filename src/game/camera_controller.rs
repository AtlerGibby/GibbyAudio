use bevy::{input::mouse::AccumulatedMouseMotion, prelude::*};

#[derive(Component)]
pub struct CameraController{
    pub rotation : Vec2,
    pub rotation_lock : f32,
    pub sensitivity : f32
}

pub fn update_camera_controller(
    mouse_motion : Res<AccumulatedMouseMotion>,
    mut camera_query : Query<(&mut CameraController, &mut Transform)>
){
    if let Ok((mut camera_controller, mut transform)) = camera_query.single_mut() {
        if mouse_motion.delta != Vec2::ZERO {
            let delta = mouse_motion.delta;
            camera_controller.rotation.x -= delta.y * camera_controller.sensitivity;
            camera_controller.rotation.y -= delta.x * camera_controller.sensitivity;
            camera_controller.rotation.x = f32::clamp(camera_controller.rotation.x, -camera_controller.rotation_lock, camera_controller.rotation_lock);
        } 
        let y_quat = Quat::from_axis_angle(Vec3::Y,camera_controller.rotation.y.to_radians());
        let x_quat = Quat::from_axis_angle(Vec3::X,camera_controller.rotation.x.to_radians());
        transform.rotation = y_quat * x_quat;
    }
}