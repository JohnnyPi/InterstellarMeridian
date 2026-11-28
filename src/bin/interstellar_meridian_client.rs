use bevy::prelude::*;
use interstellar_meridian::application::{Runtime, RuntimeConfig};
use interstellar_meridian::simulation::Command;

#[derive(Component)]
struct FixtureView;

fn main() -> Result<(), String> {
    let runtime =
        Runtime::new(RuntimeConfig::default()).map_err(|error| format!("initialize: {error:?}"))?;
    App::new()
        .insert_resource(runtime)
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title:
                    "Interstellar Meridian | Right/Left: transfer; Space: invalid transfer".into(),
                ..default()
            }),
            ..default()
        }))
        .add_systems(Startup, setup)
        .add_systems(Update, (handle_input, project_observation).chain())
        .run();
    Ok(())
}

fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        FixtureView,
        Mesh3d(meshes.add(Cuboid::new(1.0, 1.0, 1.0))),
        MeshMaterial3d(materials.add(Color::srgb(0.18, 0.65, 0.95))),
        Transform::default(),
    ));
    commands.spawn((
        PointLight {
            intensity: 1_000_000.0,
            ..default()
        },
        Transform::from_xyz(3.0, 5.0, 4.0),
    ));
    commands.spawn((
        Camera3d::default(),
        Transform::from_xyz(0.0, 3.0, 8.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn handle_input(keys: Res<ButtonInput<KeyCode>>, mut runtime: ResMut<Runtime>) {
    let command = if keys.just_pressed(KeyCode::ArrowRight) {
        Some(Command::TransferToBalance(1))
    } else if keys.just_pressed(KeyCode::ArrowLeft) {
        Some(Command::TransferToReserve(1))
    } else if keys.just_pressed(KeyCode::Space) {
        Some(Command::TransferToBalance(21))
    } else {
        None
    };
    if let Some(command) = command {
        match runtime.submit(command) {
            Ok(observation) => println!("Committed: {observation:?}"),
            Err(error) => eprintln!("Rejected: {error:?}"),
        }
    }
}

fn project_observation(runtime: Res<Runtime>, mut views: Query<&mut Transform, With<FixtureView>>) {
    if let Ok(observation) = runtime.observe() {
        for mut transform in &mut views {
            transform.translation.x = (observation.balance as f32 - 10.0) * 0.25;
        }
    }
}
