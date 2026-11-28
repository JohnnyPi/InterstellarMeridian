//! Synthetic, non-canonical material fixture for the runtime boundary.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Observation {
    pub balance: u64,
    pub reserve: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    TransferToBalance(u64),
    TransferToReserve(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    InvalidAmount,
    InsufficientBalance,
    NotRunning,
    IntegrityFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Ready,
    Running,
    Stopped,
    Failed,
}

pub(crate) struct Simulation {
    material: Observation,
}

impl Simulation {
    pub(crate) fn new(balance: u64, reserve: u64) -> Option<Self> {
        let material = Observation { balance, reserve };
        Self::valid(material).then_some(Self { material })
    }

    fn valid(material: Observation) -> bool {
        material.balance.checked_add(material.reserve) == Some(20)
    }

    pub(crate) fn observe(&self) -> Observation {
        self.material
    }

    pub(crate) fn apply(&mut self, command: Command) -> Result<Observation, CommandError> {
        if !Self::valid(self.material) {
            return Err(CommandError::IntegrityFailure);
        }
        let (source, destination, amount) = match command {
            Command::TransferToBalance(amount) => {
                (self.material.reserve, self.material.balance, amount)
            }
            Command::TransferToReserve(amount) => {
                (self.material.balance, self.material.reserve, amount)
            }
        };
        if amount == 0 {
            return Err(CommandError::InvalidAmount);
        }
        let source = source
            .checked_sub(amount)
            .ok_or(CommandError::InsufficientBalance)?;
        let destination = destination
            .checked_add(amount)
            .ok_or(CommandError::IntegrityFailure)?;
        let candidate = match command {
            Command::TransferToBalance(_) => Observation {
                balance: destination,
                reserve: source,
            },
            Command::TransferToReserve(_) => Observation {
                balance: source,
                reserve: destination,
            },
        };
        if !Self::valid(candidate) {
            return Err(CommandError::IntegrityFailure);
        }
        self.material = candidate;
        Ok(candidate)
    }

    #[cfg(test)]
    pub(crate) fn corrupt_for_test(&mut self) {
        self.material.reserve = 99;
    }
}
