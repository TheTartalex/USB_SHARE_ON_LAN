//! Trasmissione dell'input in AutoShare: mouse e tastiera del principale
//! comandano tutte le postazioni collegate insieme.
//!
//! Qui c'è la parte indipendente dal sistema: il protocollo degli eventi,
//! la conversione del movimento del mouse per ogni schermo e lo stato dei
//! tasti premuti (per rilasciarli tutti alla disconnessione: mai tasti
//! "incastrati"). Cattura e riproduzione (Raw Input/SendInput, evdev/uinput,
//! IOHID/CGEvent) stanno nei moduli di piattaforma.

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// Evento trasmesso dal principale alle postazioni.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum InputEvent {
    /// Movimento relativo in conteggi del mouse.
    MouseMove { dx: i32, dy: i32 },
    /// Posizione assoluta normalizzata 0..=1 (modalità proporzionale).
    MouseAbs { x: f32, y: f32 },
    MouseButton { button: MouseButton, down: bool },
    /// Rotella: unità da 1/120 di scatto (come Windows).
    Wheel { dx: i32, dy: i32 },
    /// Codice fisico del tasto (HID usage page 0x07), indipendente dal layout.
    Key { usage: u16, down: bool },
    /// Rilascia tutto: inviato alla disconnessione e dal tasto di emergenza.
    ReleaseAll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MouseMapping {
    /// Stesso spostamento su ogni schermo.
    #[default]
    Relative,
    /// Stessa posizione in proporzione su tutti gli schermi.
    Proportional,
}

/// Schermo (area di lavoro virtuale) di una postazione.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
}

/// Puntatore del principale, tenuto in coordinate normalizzate per la
/// modalità proporzionale.
#[derive(Debug, Clone, Copy)]
pub struct PointerTracker {
    pub screen: Screen,
    pub x: f64,
    pub y: f64,
}

impl PointerTracker {
    pub fn new(screen: Screen) -> Self {
        Self { screen, x: screen.width as f64 / 2.0, y: screen.height as f64 / 2.0 }
    }

    /// Applica un movimento relativo e restituisce l'evento da trasmettere.
    pub fn apply(&mut self, dx: i32, dy: i32, mapping: MouseMapping) -> InputEvent {
        self.x = (self.x + dx as f64).clamp(0.0, (self.screen.width.max(1) - 1) as f64);
        self.y = (self.y + dy as f64).clamp(0.0, (self.screen.height.max(1) - 1) as f64);
        match mapping {
            MouseMapping::Relative => InputEvent::MouseMove { dx, dy },
            MouseMapping::Proportional => InputEvent::MouseAbs {
                x: (self.x / (self.screen.width.max(2) - 1) as f64) as f32,
                y: (self.y / (self.screen.height.max(2) - 1) as f64) as f32,
            },
        }
    }
}

/// Converte una posizione normalizzata nei pixel dello schermo di arrivo.
pub fn to_screen(x: f32, y: f32, s: Screen) -> (u32, u32) {
    let px = (x.clamp(0.0, 1.0) as f64 * (s.width.max(1) - 1) as f64).round() as u32;
    let py = (y.clamp(0.0, 1.0) as f64 * (s.height.max(1) - 1) as f64).round() as u32;
    (px, py)
}

/// Tasti e pulsanti premuti su una postazione, per poterli rilasciare.
#[derive(Debug, Default, Clone)]
pub struct KeyTracker {
    keys: BTreeSet<u16>,
    buttons: Vec<MouseButton>,
}

impl KeyTracker {
    /// Registra un evento; restituisce `false` se è un duplicato da
    /// scartare (es. rilascio di un tasto mai premuto).
    pub fn observe(&mut self, ev: &InputEvent) -> bool {
        match *ev {
            InputEvent::Key { usage, down: true } => {
                self.keys.insert(usage);
                true
            }
            InputEvent::Key { usage, down: false } => self.keys.remove(&usage),
            InputEvent::MouseButton { button, down: true } => {
                if !self.buttons.contains(&button) {
                    self.buttons.push(button);
                }
                true
            }
            InputEvent::MouseButton { button, down: false } => {
                let before = self.buttons.len();
                self.buttons.retain(|b| *b != button);
                before != self.buttons.len()
            }
            InputEvent::ReleaseAll => {
                self.keys.clear();
                self.buttons.clear();
                true
            }
            _ => true,
        }
    }

    pub fn pressed(&self) -> usize {
        self.keys.len() + self.buttons.len()
    }

    /// Eventi di rilascio per tutto ciò che risulta premuto (modificatori
    /// per ultimi, così Ctrl+Alt+... non lascia combinazioni a metà).
    pub fn release_all(&mut self) -> Vec<InputEvent> {
        let mut out: Vec<InputEvent> = self.buttons.drain(..).map(|button| InputEvent::MouseButton { button, down: false }).collect();
        let (mods, normal): (Vec<u16>, Vec<u16>) = std::mem::take(&mut self.keys).into_iter().partition(|u| is_modifier(*u));
        out.extend(normal.into_iter().chain(mods).map(|usage| InputEvent::Key { usage, down: false }));
        out
    }
}

/// Modificatori HID: 0xE0..=0xE7 (Ctrl, Shift, Alt, GUI sinistri e destri).
pub fn is_modifier(usage: u16) -> bool {
    (0xE0..=0xE7).contains(&usage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_and_proportional_mouse() {
        let mut p = PointerTracker::new(Screen { width: 1921, height: 1081 });
        assert_eq!(p.apply(10, -5, MouseMapping::Relative), InputEvent::MouseMove { dx: 10, dy: -5 });
        let InputEvent::MouseAbs { x, y } = p.apply(-10_000, 10_000, MouseMapping::Proportional) else { panic!() };
        assert_eq!((x, y), (0.0, 1.0));
        // Stessa proporzione su un ultrawide e su un 1366×768.
        assert_eq!(to_screen(0.5, 0.5, Screen { width: 3441, height: 1441 }), (1720, 720));
        assert_eq!(to_screen(1.0, 0.0, Screen { width: 1366, height: 768 }), (1365, 0));
    }

    #[test]
    fn keys_released_on_disconnect() {
        let mut k = KeyTracker::default();
        for ev in [
            InputEvent::Key { usage: 0xE0, down: true },
            InputEvent::Key { usage: 0x06, down: true },
            InputEvent::MouseButton { button: MouseButton::Left, down: true },
        ] {
            assert!(k.observe(&ev));
        }
        assert!(!k.observe(&InputEvent::Key { usage: 0x07, down: false }));
        assert_eq!(k.pressed(), 3);
        let rel = k.release_all();
        assert_eq!(
            rel,
            vec![
                InputEvent::MouseButton { button: MouseButton::Left, down: false },
                InputEvent::Key { usage: 0x06, down: false },
                InputEvent::Key { usage: 0xE0, down: false },
            ]
        );
        assert_eq!(k.pressed(), 0);
    }
}
