//! Il VU meter nel display: due barre a tacche (sinistro e destro) con il segno del picco.
//!
//! I livelli arrivano dall'elemento `level` di GStreamer, un po' in anticipo
//! rispetto a quello che si sente: li teniamo in coda e li mostriamo quando la
//! riproduzione raggiunge il loro istante.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use gtk::prelude::*;

/// Sotto questo livello la barra è vuota.
const FONDO_DB: f64 = -42.0;
/// Quanto scende la barra, e quanto il picco, a ogni aggiornamento (frazione della scala).
const CADUTA: f64 = 0.06;
const CADUTA_PICCO: f64 = 0.012;
const TACCHE: u32 = 32;

#[derive(Clone, Copy, Default)]
struct Canale {
    barra: f64,
    picco: f64,
}

impl Canale {
    /// Sale di scatto, scende piano.
    fn muovi(&mut self, livello: f64, picco: f64) {
        self.barra = livello.max(self.barra - CADUTA);
        self.picco = picco.max(self.picco - CADUTA_PICCO).max(self.barra);
    }
}

/// Un campione: l'istante nel brano, poi livello e picco dei due canali (0–1).
struct Campione {
    istante: gst::ClockTime,
    canali: [(f64, f64); 2],
}

#[derive(Default)]
struct Dati {
    coda: VecDeque<Campione>,
    ultimo: [(f64, f64); 2],
    canali: [Canale; 2],
}

#[derive(Clone)]
pub struct VuMeter {
    area: gtk::DrawingArea,
    dati: Rc<RefCell<Dati>>,
}

/// L'elemento `level`, che manda un messaggio con i livelli 30 volte al secondo.
pub fn misuratore() -> Option<gst::Element> {
    gst::ElementFactory::make("level")
        .property("interval", 33_000_000u64)
        .property("post-messages", true)
        .build()
        .ok()
}

/// Decibel (0 = massimo) in frazione della barra.
fn frazione(db: f64) -> f64 {
    ((db - FONDO_DB) / -FONDO_DB).clamp(0.0, 1.0)
}

/// Un campo del messaggio: un valore in decibel per canale.
fn valori(dati: &gst::StructureRef, campo: &str) -> Vec<f64> {
    dati.value(campo)
        .ok()
        .and_then(|v| v.get::<&gst::glib::ValueArray>().ok())
        .map(|a| a.iter().filter_map(|v| v.get::<f64>().ok()).collect())
        .unwrap_or_default()
}

impl VuMeter {
    pub fn new() -> Self {
        let area = gtk::DrawingArea::new();
        area.set_content_height(14);
        area.set_margin_top(4);
        let dati = Rc::new(RefCell::new(Dati::default()));
        let d = dati.clone();
        area.set_draw_func(move |_, cr, larghezza, altezza| {
            let d = d.borrow();
            let passo = f64::from(larghezza) / f64::from(TACCHE);
            let alta = (f64::from(altezza) - 2.0) / 2.0;
            for (riga, canale) in d.canali.iter().enumerate() {
                let y = riga as f64 * (alta + 2.0);
                let accese = (canale.barra * f64::from(TACCHE)).round() as u32;
                let picco = (canale.picco * f64::from(TACCHE)).round() as u32;
                for i in 0..TACCHE {
                    // Verde, poi giallo, rosso vicino al massimo.
                    let (r, g, b) = match i * 100 / TACCHE {
                        0..65 => (0.36, 0.94, 0.48),
                        65..87 => (0.95, 0.82, 0.25),
                        _ => (0.95, 0.30, 0.25),
                    };
                    // Le tacche spente si intravedono appena.
                    let acceso = i < accese || (picco > 0 && i + 1 == picco);
                    cr.set_source_rgba(r, g, b, if acceso { 1.0 } else { 0.13 });
                    cr.rectangle(f64::from(i) * passo, y, (passo - 1.5).max(1.0), alta);
                    let _ = cr.fill();
                }
            }
        });
        VuMeter { area, dati }
    }

    pub fn widget(&self) -> &gtk::DrawingArea {
        &self.area
    }

    /// Un messaggio del bus: se è del misuratore, mette i livelli in coda.
    pub fn ricevi(&self, messaggio: &gst::StructureRef) {
        if messaggio.name() != "level" {
            return;
        }
        let Ok(istante) = messaggio.get::<u64>("stream-time") else {
            return;
        };
        let (rms, picchi) = (valori(messaggio, "rms"), valori(messaggio, "peak"));
        // Un file mono muove tutte e due le barre.
        let canale = |i: usize| {
            let v = |x: &[f64]| x.get(i).or(x.first()).map_or(0.0, |db| frazione(*db));
            (v(&rms), v(&picchi))
        };
        let mut d = self.dati.borrow_mut();
        d.coda.push_back(Campione {
            istante: gst::ClockTime::from_nseconds(istante),
            canali: [canale(0), canale(1)],
        });
        // Non deve crescere senza limite se la riproduzione resta indietro.
        while d.coda.len() > 300 {
            d.coda.pop_front();
        }
    }

    /// Cambio di brano, stop o salto: i livelli in coda non valgono più.
    pub fn dimentica(&self) {
        let mut d = self.dati.borrow_mut();
        d.coda.clear();
        d.ultimo = Default::default();
    }

    /// Un passo dell'animazione; `posizione` è `None` se non sta suonando.
    pub fn aggiorna(&self, posizione: Option<gst::ClockTime>) {
        let mut d = self.dati.borrow_mut();
        match posizione {
            Some(ora) => {
                while d.coda.front().is_some_and(|c| c.istante <= ora) {
                    if let Some(c) = d.coda.pop_front() {
                        d.ultimo = c.canali;
                    }
                }
            }
            None => d.ultimo = Default::default(),
        }
        let prima: Vec<(f64, f64)> = d.canali.iter().map(|c| (c.barra, c.picco)).collect();
        let ultimo = d.ultimo;
        for (canale, (livello, picco)) in d.canali.iter_mut().zip(ultimo) {
            canale.muovi(livello, picco);
        }
        // Ridisegna solo se qualcosa si è mosso.
        if d.canali
            .iter()
            .zip(prima)
            .any(|(c, p)| (c.barra, c.picco) != p)
        {
            self.area.queue_draw();
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn scala_e_caduta() {
        assert_eq!(frazione(0.0), 1.0);
        assert_eq!(frazione(-21.0), 0.5);
        assert_eq!(frazione(-90.0), 0.0);
        let mut c = Canale::default();
        c.muovi(0.8, 0.9);
        assert_eq!((c.barra, c.picco), (0.8, 0.9));
        c.muovi(0.0, 0.0);
        assert!(c.barra < 0.8 && c.barra > 0.7);
        assert!(c.picco > c.barra);
    }
}
