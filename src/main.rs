use interstellar_meridian::application::{Runtime, RuntimeConfig, build_headless};
use interstellar_meridian::simulation::Command;

fn main() -> Result<(), String> {
    let mut app = build_headless(RuntimeConfig::default())
        .map_err(|error| format!("initialize: {error:?}"))?;
    app.update();
    let mut runtime = app.world_mut().resource_mut::<Runtime>();
    runtime
        .submit(Command::TransferToBalance(1))
        .map_err(|error| format!("command: {error:?}"))?;
    runtime
        .advance(5)
        .map_err(|error| format!("advance: {error:?}"))?;
    runtime.stop();
    println!("{}", interstellar_meridian::BOOTSTRAP_MESSAGE);
    Ok(())
}
