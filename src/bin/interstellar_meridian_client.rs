use std::time::Instant;

use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use interstellar_meridian::application::{Runtime, RuntimeConfig};
use interstellar_meridian::clock::{AdvanceError, ExecutionMode};
use interstellar_meridian::simulation::{Command, TickReport};

#[derive(Component)]
struct FixtureView;

fn main() -> Result<(), String> {
    let runtime = Runtime::new_from_content_file(RuntimeConfig::default(), "content/fixture.json")
        .map_err(|error| format!("initialize: {error:?}"))?;
    App::new()
        .insert_resource(runtime)
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Interstellar Meridian | Paused".into(),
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

fn handle_input(
    keys: Res<ButtonInput<KeyCode>>,
    mut runtime: ResMut<Runtime>,
    mut anchor: Local<Option<Instant>>,
) {
    let now = Instant::now();
    let toggled = keys.just_pressed(KeyCode::Space);
    if toggled {
        let result = if runtime.mode() == ExecutionMode::Paused {
            runtime.run()
        } else {
            runtime.pause()
        };
        if let Err(error) = result {
            eprintln!("Control rejected: {error:?}");
        }
        // Never admit the elapsed interval crossing a pause/resume boundary.
        *anchor = None;
    }
    // Explicit input order, independent of ECS iteration or input event ordering.
    for (key, command) in [
        (KeyCode::ArrowRight, Command::TransferToBalance(1)),
        (KeyCode::ArrowLeft, Command::TransferToReserve(1)),
        (KeyCode::KeyI, Command::TransferToBalance(21)),
    ] {
        if keys.just_pressed(key) {
            match runtime.submit(command) {
                Ok(()) => println!("Queued for next tick: {command:?}"),
                Err(error) => eprintln!("Admission rejected: {error:?}"),
            }
        }
    }
    if runtime.mode() == ExecutionMode::Paused {
        *anchor = None;
        if keys.just_pressed(KeyCode::KeyN) {
            report_results(runtime.advance(1));
        }
    } else if let Some(previous) = anchor.replace(now) {
        report_results(runtime.service_wall_sample(now.checked_duration_since(previous)));
    }
}

fn report_results(result: Result<Vec<TickReport>, AdvanceError>) {
    let reports = match result {
        Ok(reports) => reports,
        Err(AdvanceError::Fatal { committed }) => {
            eprintln!("Fatal tick failure: runtime quarantined");
            committed
        }
        Err(error) => {
            eprintln!("Advancement rejected: {error:?}");
            return;
        }
    };
    // Do not log every idle tick; only report resolved work.
    for report in reports {
        for outcome in report.outcomes {
            println!(
                "Tick {} | {:?} #{}: {:?}",
                report.observation.tick, outcome.phase, outcome.sequence, outcome.result
            );
        }
    }
}

fn project_observation(
    runtime: Res<Runtime>,
    mut views: Query<&mut Transform, With<FixtureView>>,
    mut windows: Query<&mut Window, With<PrimaryWindow>>,
) {
    let title = match runtime.tick_observation() {
        Ok(observation) => {
            for mut transform in &mut views {
                transform.translation.x = (observation.material.balance as f32 - 10.0) * 0.25;
            }
            format!(
                "Interstellar Meridian | {:?} | tick {} | {}.{} s | balance {} reserve {} | Space/N/Arrows/I",
                runtime.mode(),
                observation.tick,
                observation.tick / 10,
                observation.tick % 10,
                observation.material.balance,
                observation.material.reserve
            )
        }
        Err(_) => format!(
            "Interstellar Meridian | FAILED | last committed tick {} | close to exit",
            runtime.last_committed_tick()
        ),
    };
    for mut window in &mut windows {
        if window.title != title {
            window.title.clone_from(&title);
        }
    }
}
