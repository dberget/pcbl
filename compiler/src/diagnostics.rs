// SPDX-License-Identifier: Apache-2.0
//! Accumulate independent errors. Stop before a later phase could rely
//! on incomplete or contradictory state.
use anyhow::{ensure, Result};
#[derive(Default)]
pub struct Diagnostics(Vec<String>);
impl Diagnostics {
    pub fn add(&mut self, message: String) {
        if self.0.len() < 100 {
            self.0.push(message)
        }
    }
    pub fn record(&mut self, result: Result<()>) {
        if let Err(e) = result {
            self.add(format!("{e:#}"))
        }
    }
    pub fn finish(self) -> Result<()> {
        ensure!(self.0.is_empty(), "{}", self.0.join("\n"));
        Ok(())
    }
}
