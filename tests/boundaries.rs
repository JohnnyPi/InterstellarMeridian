use interstellar_meridian::application::{BootError, Runtime, RuntimeConfig, build_headless};
use interstellar_meridian::simulation::{Command, CommandError, Observation, Phase};

#[test]
fn boot_is_ready_and_idle_updates_do_not_mutate() {
    let mut app = build_headless(RuntimeConfig::default()).unwrap();
    let before = app.world().resource::<Runtime>().observe().unwrap();
    assert_eq!(
        before,
        Observation {
            balance: 10,
            reserve: 10
        }
    );
    assert_eq!(app.world().resource::<Runtime>().phase(), Phase::Ready);
    for _ in 0..5 {
        app.update();
    }
    assert_eq!(app.world().resource::<Runtime>().observe().unwrap(), before);
    assert_eq!(app.world().resource::<Runtime>().phase(), Phase::Ready);
}

#[test]
fn invalid_boot_never_publishes_a_runtime() {
    assert!(matches!(
        build_headless(RuntimeConfig {
            initial_balance: 21,
            initial_reserve: 0
        }),
        Err(BootError::InvalidInitialState)
    ));
    assert!(matches!(
        build_headless(RuntimeConfig {
            initial_balance: 10,
            initial_reserve: 9
        }),
        Err(BootError::InvalidInitialState)
    ));
}

#[test]
fn valid_transfer_commits_both_values_and_rejection_preserves_them() {
    let mut app = build_headless(RuntimeConfig::default()).unwrap();
    let mut runtime = app.world_mut().resource_mut::<Runtime>();
    runtime.submit(Command::TransferToBalance(3)).unwrap();
    assert_eq!(runtime.observe().unwrap().balance, 10);
    let committed = runtime.advance(1).unwrap()[0].observation.material;
    assert_eq!(
        committed,
        Observation {
            balance: 13,
            reserve: 7
        }
    );
    assert_eq!(runtime.observe().unwrap(), committed);
    assert_eq!(runtime.phase(), Phase::Running);
    for amount in [0, 8, u64::MAX] {
        runtime.submit(Command::TransferToBalance(amount)).unwrap();
        assert!(runtime.advance(1).unwrap()[0].outcomes[0].result.is_err());
        assert_eq!(runtime.observe().unwrap(), committed);
    }
    runtime.submit(Command::TransferToReserve(3)).unwrap();
    assert_eq!(
        runtime.advance(1).unwrap()[0].observation.material,
        Observation {
            balance: 10,
            reserve: 10
        }
    );
}

#[test]
fn stopped_runtime_rejects_commands_without_mutation() {
    let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    runtime.submit(Command::TransferToBalance(2)).unwrap();
    let before = runtime.advance(1).unwrap()[0].observation.material;
    runtime.stop();
    assert_eq!(runtime.phase(), Phase::Stopped);
    assert_eq!(
        runtime.submit(Command::TransferToReserve(1)),
        Err(CommandError::NotRunning)
    );
    assert_eq!(runtime.observe().unwrap(), before);
}

#[test]
fn copied_observation_is_not_authoritative() {
    let runtime = Runtime::new(RuntimeConfig::default()).unwrap();
    let mut view = runtime.observe().unwrap();
    view.balance = 99;
    assert_eq!(view.balance, 99);
    assert_eq!(runtime.observe().unwrap().balance, 10);
}
