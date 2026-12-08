//! Tempo monotono in millisecondi. L'arbitro non legge mai l'orologio da sé:
//! riceve sempre `now` dall'esterno, così è deterministico e testabile.

use serde::{Deserialize, Serialize};
use std::time::Instant;

/// Istante monotono, in millisecondi da un'origine arbitraria.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Default)]
pub struct Millis(pub u64);

impl Millis {
    pub fn plus(self, d: Dur) -> Millis {
        Millis(self.0.saturating_add(d.0))
    }
    /// Tempo trascorso da `earlier` a `self` (zero se `earlier` è nel futuro).
    pub fn since(self, earlier: Millis) -> Dur {
        Dur(self.0.saturating_sub(earlier.0))
    }
}

/// Durata in millisecondi, serializzata come numero di secondi nei file di
/// impostazioni (più leggibile per chi li apre a mano).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Dur(pub u64);

impl Dur {
    pub const ZERO: Dur = Dur(0);
    pub const fn secs(s: u64) -> Dur {
        Dur(s * 1000)
    }
    pub const fn mins(m: u64) -> Dur {
        Dur(m * 60_000)
    }
    pub const fn ms(ms: u64) -> Dur {
        Dur(ms)
    }
    pub fn as_secs_f64(self) -> f64 {
        self.0 as f64 / 1000.0
    }
    pub fn half(self) -> Dur {
        Dur(self.0 / 2)
    }
}

impl Serialize for Dur {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_f64(self.as_secs_f64())
    }
}

impl<'de> Deserialize<'de> for Dur {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let secs = f64::deserialize(d)?;
        if !(secs.is_finite() && secs >= 0.0) {
            return Err(serde::de::Error::custom("durata non valida"));
        }
        Ok(Dur((secs * 1000.0).round() as u64))
    }
}

/// Orologio reale per il servizio.
#[derive(Debug, Clone)]
pub struct Clock {
    origin: Instant,
}

impl Default for Clock {
    fn default() -> Self {
        Self { origin: Instant::now() }
    }
}

impl Clock {
    pub fn now(&self) -> Millis {
        Millis(self.origin.elapsed().as_millis() as u64)
    }
}
