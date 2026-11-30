use bevy::prelude::*;
use bevy_rapier3d::prelude::*;
use crate::game::camera_controller::CameraController;
use crate::game::gibby_audio::AudioEmitter;

#[derive(Component)]
pub struct CharacterController{
    pub velocity : Vec3,
    pub gravity : f32,
    pub speed : f32,
    pub jump_power : f32,
    pub footstep_timing : f32,
    pub in_air : bool,
}

pub fn update_character_controller(
    keys : Res<ButtonInput<KeyCode>>,
    time : Res<Time<Fixed>>,
    mut child_query: Query<(&ChildOf, &mut AudioEmitter)>,
    mut camera_query : Query<&mut CameraController>,
    mut player_query : Query<(&mut Transform, &mut CharacterController, &mut KinematicCharacterController, Option<&KinematicCharacterControllerOutput>)>
){
    if let Ok(camera_controller) = camera_query.single_mut(){
        let mut movement = Vec2::ZERO;

        if keys.pressed(KeyCode::KeyW){
            movement.y += 1.0;
        }
        if keys.pressed(KeyCode::KeyS){
            movement.y -= 1.0;
        }
        if keys.pressed(KeyCode::KeyA){
            movement.x -= 1.0;
        }
        if keys.pressed(KeyCode::KeyD){
            movement.x += 1.0;
        }


        for(_transform, mut player, mut controller, controller_output) in player_query.iter_mut(){
            if let Some(output) = controller_output{
                if output.grounded || (player.velocity.y < 0.1 && player.velocity.y > 0.1) {
                    if player.in_air {
                        player.in_air = false;
                        for (index, (_parent, mut emitter)) in child_query.iter_mut().enumerate(){
                            if index == 2 {
                                emitter.play_at_position_with_random_pitch_and_volume(
                                    0.0,
                                    0.9,
                                    1.1,
                                    0.9,
                                    1.1
                                );
                            }
                        }
                    }
                    player.velocity = Vec3::ZERO;
                    if keys.pressed(KeyCode::Space){
                        player.velocity.y += player.jump_power;
                        player.in_air = true;
                        for (index, (_parent, mut emitter)) in child_query.iter_mut().enumerate(){
                            if index == 1 {
                                emitter.play_at_position_with_random_pitch_and_volume(
                                    0.0,
                                    0.9,
                                    1.1,
                                    1.0,
                                    1.3
                                );
                            }
                        }
                    }
                }
                else {
                    player.in_air = true;
                }
            }

            let camera_rotation_converted = -camera_controller.rotation.y.to_radians() - 90.0_f32.to_radians();
            let forward = Vec2::new(f32::cos(camera_rotation_converted), f32::sin(camera_rotation_converted));
            let right = Vec2::new(-forward.y, forward.x);

            if let Some(direction) = (forward*movement.y + right*movement.x).try_normalize(){
                player.velocity.x = direction.x * player.speed;
                player.velocity.z = direction.y * player.speed;
            }
            if (player.velocity.x != 0.0 || player.velocity.z != 0.0) && player.in_air == false{
                player.footstep_timing += time.timestep().as_secs_f32();
                if player.footstep_timing > 0.4 {
                    for (index, (_parent, mut emitter)) in child_query.iter_mut().enumerate(){
                        if index == 0 {
                            emitter.play_at_position_with_random_pitch_and_volume(
                                0.0,
                                0.75,
                                1.35,
                                0.8,
                                1.1
                            );
                            player.footstep_timing = 0.0;
                        }
                    }
                }
            }
            else {
                player.footstep_timing = 0.35;
            }
            player.velocity.y -= player.gravity*time.timestep().as_secs_f32();
            controller.translation = Some(player.velocity*time.timestep().as_secs_f32());
        }
    }
}