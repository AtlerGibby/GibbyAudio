use bevy::light::NotShadowCaster;
use bevy::{prelude::*, 
    audio::AudioPlugin, 
    audio::Volume,
    render::{
        settings::{PowerPreference, RenderCreation, WgpuSettings},
        RenderPlugin,
    }
};
use bevy::render::error_handler::{ErrorType, RenderErrorHandler, RenderErrorPolicy};

use bevy_rapier3d::{prelude::*};

use game::camera_controller;
use game::character_controller;

use game::gibby_audio;
//use game::symphonia_decoder;

pub mod game;


#[derive(Resource, Default)]
pub struct LevelAssets {
    level_mat : Handle<StandardMaterial>,
    ball_mat : Handle<StandardMaterial>,
    zone_mat : Handle<StandardMaterial>,
    ground : Handle<Mesh>,
    tower : Handle<Mesh>,
    ball : Handle<Mesh>,
    zone_ball : Handle<Mesh>
}


fn main() {
    App::new()
        //.add_plugins(DefaultPlugins)
        .insert_resource(RenderErrorHandler(
            |error, _main_world, _render_world| match error.ty {
                ErrorType::DeviceLost => RenderErrorPolicy::Recover(default()),
                ErrorType::OutOfMemory => RenderErrorPolicy::StopRendering,
                ErrorType::Validation => RenderErrorPolicy::Ignore,
                ErrorType::Internal => panic!(),
            },
        ))
        .add_plugins(DefaultPlugins
            .set(AudioPlugin {
                global_volume: Volume::Linear(1.0).into(),
                ..default()})
            .set(RenderPlugin {
                render_creation: RenderCreation::Automatic(Box::new(WgpuSettings {
                power_preference: PowerPreference::HighPerformance,
                //power_preference: PowerPreference::LowPower, <- To use the iGPU if you have both a dedicated and integrated GPU
                ..default()
            })),
            ..default()
        }))
        .add_plugins(game::GamePlugin)
        .add_plugins(RapierPhysicsPlugin::<NoUserData>::default())
        .add_plugins(RapierDebugRenderPlugin::default())
        .init_resource::<LevelAssets>()
        .add_systems(Startup, setup_player)
        .add_systems(Startup, setup_level)
        .add_systems(Update, testing_gibby_audio)
        .run();

}

fn setup_player(
    mut gibby_resources: ResMut<gibby_audio::GibbyAudioResources>,
    mut commands: Commands,
) {
    // Spawn a camera for the player and make it a child of the player
    let camera_entity = commands.spawn((
        Camera3d::default(),
        Transform::IDENTITY,//from_xyz(-3.0, 3.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y),
    ))
    .insert(camera_controller::CameraController{
        rotation : Vec2::ZERO,
        rotation_lock : 88.0,
        sensitivity : 0.1
    }).id();

    let player_entity = commands
    .spawn(Transform::from_xyz(-3.0, 3.0, 10.0))
    .insert(RigidBody::KinematicPositionBased)
    .insert(KinematicCharacterController{
        offset : CharacterLength::Absolute(0.01),
        ..KinematicCharacterController::default()})
    .insert(Collider::capsule(Vec3::new(0.0,-0.5,0.0), Vec3::new(0.0,0.5,0.0), 0.25))
    .insert(character_controller::CharacterController{
        velocity : Vec3::ZERO,
        gravity : 9.8 * 2.0,
        speed : 5.0,
        jump_power : 8.0,
        footstep_timing : 0.0,
        in_air : false
    })
    .id();

    let player_audio_processor: usize = 0;
    // Spawn footstep, jumping, landing audio emitters and make them children to the player
    let footstep_audio_entity = commands
        .spawn(Transform::IDENTITY)
        .insert(gibby_audio::AudioEmitter{
            audio_processor: player_audio_processor as u8,
            info: gibby_audio::new_audio_emitter_info(
            &mut gibby_resources, 
            player_audio_processor,
            "Footstep".to_string(),
            "wav".to_string(),
            0.0,
            false,
            false,
            true),
            update: false
        }).id();

    let jump_audio_entity = commands
        .spawn(Transform::IDENTITY)
        .insert(gibby_audio::AudioEmitter{
            audio_processor: player_audio_processor as u8,
            info: gibby_audio::new_audio_emitter_info(
            &mut gibby_resources, 
            player_audio_processor,
            "Jump".to_string(),
            "wav".to_string(),
            0.0,
            false,
            false,
            true),
            update: false
        }).id();

    let landing_audio_entity = commands
        .spawn(Transform::IDENTITY)
        .insert(gibby_audio::AudioEmitter{
            audio_processor: player_audio_processor as u8,
            info: gibby_audio::new_audio_emitter_info(
            &mut gibby_resources, 
            player_audio_processor,
            "Landing".to_string(),
            "wav".to_string(),
            0.0,
            false,
            false,
            true),
            update: false
        }).id();

    commands.entity(player_entity).add_child(camera_entity);
    commands.entity(player_entity).add_child(footstep_audio_entity);
    commands.entity(player_entity).add_child(jump_audio_entity);
    commands.entity(player_entity).add_child(landing_audio_entity);

    // Add an audio bus with reverb to the first audio processor
    let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
    effects_vec.push(gibby_audio::AudioEffect::Reverb { fade: 0.9, comb_filter_feedback: 0.85, all_pass_feedback: 0.5, wet: 1.0, dry: 0.25 });
    gibby_audio::new_audio_bus(&mut gibby_resources, &mut commands,
        0,
        1,
        0,
        1.0,
        gibby_audio::AudioBusOutputType::LR,
        effects_vec);
}

fn setup_level(
    mut commands: Commands,
    mut level_assets: ResMut<LevelAssets>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut gibby_resources: ResMut<gibby_audio::GibbyAudioResources>
){
    // Create all material and mesh resources
    let level_mat = materials.add(StandardMaterial{
        base_color : Color::WHITE,
        ..default()
    });

    let ball_mat = materials.add(StandardMaterial{
        base_color : Color::LinearRgba(LinearRgba{red: 1.0, green: 1.0, blue: 1.0, alpha: 0.5}),
        emissive : LinearRgba{red: 1.0, green: 1.0, blue: 1.0, alpha: 1.0},
        alpha_mode : AlphaMode::Blend,
        ..default()
    });

    let zone_mat = materials.add(StandardMaterial{
        base_color : Color::LinearRgba(LinearRgba{red: 1.0, green: 1.0, blue: 1.0, alpha: 0.5}),
        emissive : LinearRgba{red: 0.0, green: 0.5, blue: 0.25, alpha: 1.0},
        alpha_mode : AlphaMode::Blend,
        cull_mode : None,
        ..default()
    });

    let ground = meshes.add(Cuboid::new(500.0, 0.1, 500.0));
    let tower = meshes.add(Cuboid::new(1.0, 1.0, 1.0));
    let ball = meshes.add(Sphere::new(0.5));
    let zone_ball = meshes.add(Sphere::new(20.0));
    
    // Spawn Ground
    commands
        .spawn(Collider::cuboid(250.0, 0.05, 250.0))
        .insert((
        Mesh3d(ground.clone()),
        MeshMaterial3d(level_mat.clone())
        ))
        .insert(Transform::from_xyz(0.0, -2.0, 0.0));

    // Spawn Tower
    commands
        .spawn(Collider::cuboid(0.5, 0.5, 0.5))
        .insert((
        Mesh3d(tower.clone()),
        MeshMaterial3d(level_mat.clone())
        ))
        .insert(Transform::from_xyz(0.0, -2.0, 0.0));


    // Example of Loading Audio Samples without Audio Emitter
    gibby_audio::new_audio_samples(
        &mut gibby_resources, 
        "FixTheAC".to_string(),
        "wav".to_string());

    // Spawn Audio Emitter Balls
    for x in 0..32 {

        let current_audio_processor = 0;
        //if x >= 16 {
        //    current_audio_processor += 1;
        //}
        //if x >= 32 {
        //    current_audio_processor += 1;
        //}
        //if x >= 48 {
        //    current_audio_processor += 1;
        //}

        let mut info: gibby_audio::AudioEmitterInfo = Default::default();
        if x % 4 == 0 {
            info = gibby_audio::new_audio_emitter_info(
                &mut gibby_resources, 
                current_audio_processor,
                "FixTheAC".to_string(),
                "wav".to_string(),
                x as f32 * 1.5,
                true,
                true,
                true);
            info.attenuation_min = 3.0;
            info.volume = 5.0;
        }
        if (x + 3) % 4 == 0 {
            info = gibby_audio::new_audio_emitter_info(
                &mut gibby_resources, 
                current_audio_processor,
                "BananaSplit".to_string(),
                "wav".to_string(),
                x as f32 * 1.5,
                true,
                true,
                true);
            info.attenuation_min = 3.0;
            info.volume = 5.0;
        }
        if (x + 2) % 4 == 0 {
            info = gibby_audio::new_audio_emitter_info(
                &mut gibby_resources, 
                current_audio_processor,
                "XueAndTux".to_string(),
                "wav".to_string(),
                x as f32 * 1.5,
                true,
                true,
                true);
            info.attenuation_min = 3.0;
            info.volume = 8.0;
        }
        if (x + 1) % 4 == 0 {
            info = gibby_audio::new_audio_emitter_info(
                &mut gibby_resources, 
                current_audio_processor,
                "CultureDotCom".to_string(),
                "wav".to_string(),
                x as f32 * 1.5,
                true,
                true,
                true);
            info.attenuation_min = 3.0;
            info.volume = 5.0;
        }

        /*
        info = gibby_audio::new_audio_emitter_info(
            &mut gibby_resources, 
            current_audio_processor,
            "LowSpec".to_string(),
            "wav".to_string(),
            x as f32 * 0.5 + 25.0,
            true,
            true,
            true);
        info.attenuation_min = 3.0;
        info.volume = 3.0;

        if (x + 7) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::LowPass { frequency_cutoff: 500.0, q_factor: 0.707 });
            info.effects = effects_vec;
        }
        if (x + 6) % 8 == 0 {
            info.volume = 4.0;
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::HighPass { frequency_cutoff: 2500.0, q_factor: 0.707 });
            info.effects = effects_vec;
        }
        if (x + 5) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::Chorus { delay: 32768, input_volume: 0.5, voice_count: 3, oscillation_speed: 0.00001 });
            info.effects = effects_vec;
        }
        if (x + 4) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::Distortion { multiplier: 10.0, distortion_cap: 0.3 });
            info.effects = effects_vec;
        }
        if (x + 3) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::Delay { delay: 32768, input_volume: 0.5, voice_count: 3 });
            info.effects = effects_vec;
        }
        if (x + 2) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::PitchShifter { semitones: 5.0 });
            info.effects = effects_vec;
        }
        if (x + 1) % 8 == 0 {
            let mut effects_vec: Vec<gibby_audio::AudioEffect> = Default::default();
            effects_vec.push(gibby_audio::AudioEffect::Reverb { fade: 0.9, comb_filter_feedback: 0.85, all_pass_feedback: 0.5, wet: 1.0, dry: 0.25 });
            info.effects = effects_vec;
        }*/

        commands
            .spawn(RigidBody::Dynamic)
            .insert(Collider::ball(0.5))
            .insert(Restitution::coefficient(0.7))
            .insert(Damping {linear_damping: 0.25, angular_damping: 0.25,})
            .insert((
            Mesh3d(ball.clone()),
            MeshMaterial3d(ball_mat.clone())
            ))
            .insert(gibby_audio::AudioEmitter{
                audio_processor: current_audio_processor as u8,
                info: info,
                update: false
            })
            //.insert(symphonia_decoder::DecodedAudioPlayer) // Only set up to work with 1 audio source
            .insert(Transform::from_xyz(0.0 + x as f32 * 1.5, 4.0, 0.0));
    }

    // Spawn Reverb Zone
    commands
        .spawn((
        Mesh3d(zone_ball.clone()),
        MeshMaterial3d(zone_mat.clone()),
        NotShadowCaster
        ))
        .insert(gibby_audio::ReverbZone{
            inner_radius: 5.0,
            outer_radius: 20.0,
            reverb_bus: 1,
            non_reverb_bus: 0
        })
        .insert(Transform::from_xyz(0.0, -2.0, 40.0));

    // Spawn Light
    commands
        .spawn((DirectionalLight{
                illuminance : light_consts::lux::OVERCAST_DAY,
                shadow_maps_enabled : true,
                ..default()
            },
            Transform::from_xyz(100.0, 200.0, 100.0).looking_at(Vec3::ZERO, Vec3::Y)
        ));

    // Save our level assets
    level_assets.level_mat = level_mat;
    level_assets.ball_mat = ball_mat;
    level_assets.zone_mat = zone_mat;
    level_assets.ground = ground;
    level_assets.tower = tower;
    level_assets.ball = ball;
    level_assets.zone_ball = zone_ball;
}

fn testing_gibby_audio (
    keys : Res<ButtonInput<KeyCode>>,
    mut audio_emitter_query: Query<(&mut gibby_audio::AudioEmitter, Entity), With<Mesh3d>>,
    mut audio_bus_query: Query<&mut gibby_audio::AudioBus>,
    mut gibby_resources: ResMut<gibby_audio::GibbyAudioResources>,
    
    mut commands: Commands,
    level_assets: ResMut<LevelAssets>,
){
    if keys.just_pressed(KeyCode::KeyO) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.play_at_position(15.0);
            println!("Play At Position");
        }
    }
    if keys.just_pressed(KeyCode::KeyP) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.toggle_pause();
            println!("Pause Toggle");
        }
    }
    if keys.just_pressed(KeyCode::KeyL) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.stop_and_reset(&mut gibby_resources);
            println!("Stop And Reset");
        }
    }

    if keys.just_pressed(KeyCode::KeyB) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.disconnect_audio_resource(&mut gibby_resources);
            println!("Disconnect Audio Resource");
        }
    }
    if keys.just_pressed(KeyCode::KeyN) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            let audio_processor = emitter.audio_processor;
            let file_name = "DontEatMyLunch".to_string(); //emitter.info.file_name.clone();
            let file_extension = "wav".to_string(); //emitter.info.file_ext.clone();
            let loopable = emitter.info.loopable;
            let use_decoder = emitter.info.realtime_decoding;
            emitter.set_audio_file(
                audio_processor as usize,
                file_name.clone(), 
                file_extension.clone(), 
                0.0,
                true,
                loopable,
                use_decoder, 
                &mut gibby_resources);
            emitter.play_at_position(0.0);
            println!("Play Audio File -> {:?}.{:?}", file_name, file_extension);
        }
    }

    if keys.just_pressed(KeyCode::KeyJ) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.remove_or_add_low_pass(&mut gibby_resources);
            println!("Remove / Add Low Pass");
        }
    }

    if keys.just_pressed(KeyCode::KeyK) {
        for (mut emitter, _entity) in audio_emitter_query.iter_mut() {
            emitter.remove_or_add_reverb(&mut gibby_resources);
            println!("Remove / Add Reverb");
        }
    }

    if keys.just_pressed(KeyCode::KeyI) {
        let mut is_spawning = true;
        for (_emitter, entity) in audio_emitter_query.iter_mut() {
            is_spawning = false;
            commands.entity(entity).despawn();
        }
        if is_spawning {
            for x in 0..1 {
                let current_audio_processor = 0;
                let mut info: gibby_audio::AudioEmitterInfo;
                info = gibby_audio::new_audio_emitter_info(
                    &mut gibby_resources, 
                    current_audio_processor,
                    "BananaSplit".to_string(),
                    "wav".to_string(),
                    x as f32 * 0.5,
                    true,
                    true,
                    true);
                info.attenuation_min = 3.0;
                info.volume = 5.0;

                commands
                    .spawn(RigidBody::Dynamic)
                    .insert(Collider::ball(0.5))
                    .insert(Restitution::coefficient(0.7))
                    .insert(Damping {linear_damping: 0.25, angular_damping: 0.25,})
                    .insert((
                    Mesh3d(level_assets.ball.clone()),
                    MeshMaterial3d(level_assets.ball_mat.clone())
                    ))
                    .insert(gibby_audio::AudioEmitter{
                        audio_processor: current_audio_processor as u8,
                        info: info,
                        update: false
                    })
                    .insert(Transform::from_xyz(0.0 + x as f32, 4.0, 0.0));
                    
            }
        }
    }

    if keys.just_pressed(KeyCode::Comma) {
        for mut bus in audio_bus_query.iter_mut() {
            if bus.info.id == 0 {
                let previous_volume = bus.info.volume;
                bus.set_volume((previous_volume - 0.1).max(0.0));
            }
        }
        println!("Lower Volume");
    }

    if keys.just_pressed(KeyCode::Period) {
        for mut bus in audio_bus_query.iter_mut() {
            if bus.info.id == 0 {
                let previous_volume = bus.info.volume;
                bus.set_volume((previous_volume + 0.1).min(1.0));
            }
        }
        println!("Increase Volume");
    }

    if keys.just_pressed(KeyCode::Slash) {
        for mut bus in audio_bus_query.iter_mut() {
            if bus.info.output == gibby_audio::AudioBusOutputType::LR {
                bus.set_81_surround_output();
            }
            else {
                bus.set_stereo_output();
            }
        }
        println!("Surround Toggle");
    }

    if keys.just_pressed(KeyCode::Digit0) {
        gibby_resources.reset(gibby_audio::ResetAudioState::ResetFull);
        println!("Reset Audio Engine Full");
    }

    if keys.just_pressed(KeyCode::Digit9) {
        gibby_resources.reset(gibby_audio::ResetAudioState::ResetAndRestore);
        println!("Reset Audio Engine and Reorder / Restore Emitters and Resources");
    }

    if keys.just_pressed(KeyCode::Digit8) {
        gibby_resources.reset(gibby_audio::ResetAudioState::PartialResetAndRestore);
        println!("Partially Reset Audio Engine and Reorder / Restore Emitters and Resources");
    }

}