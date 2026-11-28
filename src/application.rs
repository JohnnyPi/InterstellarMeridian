//! Shared application orchestration. Neither driver owns material state.

use crate::simulation::{Command, CommandError, Observation, Phase, Simulation};
use bevy::prelude::*;

#[derive(Debug, Clone, Copy)]
pub struct RuntimeConfig {
    pub initial_balance: u64,
    pub initial_reserve: u64,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            initial_balance: 10,
            initial_reserve: 10,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BootError {
    InvalidInitialState,
}

#[derive(Resource)]
pub struct Runtime {
    simulation: Simulation,
    phase: Phase,
}

impl Runtime {
    pub fn new(config: RuntimeConfig) -> Result<Self, BootError> {
        let simulation = Simulation::new(config.initial_balance, config.initial_reserve)
            .ok_or(BootError::InvalidInitialState)?;
        Ok(Self {
            simulation,
            phase: Phase::Ready,
        })
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn observe(&self) -> Result<Observation, CommandError> {
        if self.phase == Phase::Failed {
            return Err(CommandError::IntegrityFailure);
        }
        Ok(self.simulation.observe())
    }

    pub fn submit(&mut self, command: Command) -> Result<Observation, CommandError> {
        match self.phase {
            Phase::Failed => return Err(CommandError::IntegrityFailure),
            Phase::Stopped => return Err(CommandError::NotRunning),
            Phase::Ready | Phase::Running => {}
        }
        let result = self.simulation.apply(command);
        match result {
            Ok(_) => self.phase = Phase::Running,
            Err(CommandError::IntegrityFailure) => self.phase = Phase::Failed,
            Err(_) => {}
        }
        result
    }

    pub fn stop(&mut self) {
        if self.phase != Phase::Failed {
            self.phase = Phase::Stopped;
        }
    }
}

pub fn build_headless(config: RuntimeConfig) -> Result<App, BootError> {
    let runtime = Runtime::new(config)?;
    let mut app = App::new();
    app.add_plugins(MinimalPlugins).insert_resource(runtime);
    Ok(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fatal_integrity_failure_quarantines_runtime() {
        let mut runtime = Runtime::new(RuntimeConfig::default()).unwrap();
        runtime.simulation.corrupt_for_test();
        assert_eq!(
            runtime.submit(Command::TransferToBalance(1)),
            Err(CommandError::IntegrityFailure)
        );
        assert_eq!(runtime.phase(), Phase::Failed);
        assert_eq!(runtime.observe(), Err(CommandError::IntegrityFailure));
        assert_eq!(
            runtime.submit(Command::TransferToReserve(1)),
            Err(CommandError::IntegrityFailure)
        );
        runtime.stop();
        assert_eq!(runtime.phase(), Phase::Failed);
    }
}
