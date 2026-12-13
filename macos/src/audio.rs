//! Il motore audio di macOS (AVFoundation).
//!
//! I file del disco suonano con `AVAudioPlayer`, che dà anche i livelli per il
//! VU meter; le radio (e i file che lui non apre) con `AVPlayer`. Fine brano ed
//! errori non arrivano come avvisi: la finestra li chiede col suo timer.

use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_av_foundation::{AVPlayer, AVPlayerItemStatus, AVPlayerTimeControlStatus};
use objc2_avf_audio::AVAudioPlayer;
use objc2_core_media::{CMTime, CMTimeFlags};
use objc2_foundation::{NSString, NSURL};

use rustabile_nucleo::voci::{Tratto, percorso};

enum Motore {
    File(Retained<AVAudioPlayer>),
    Rete(Retained<AVPlayer>),
}

/// Quello che il decoder sa dell'audio del brano.
#[derive(Default)]
pub struct Decodificato {
    pub frequenza: Option<i32>,
    pub canali: Option<i32>,
}

#[derive(Default)]
pub struct Audio {
    motore: Option<Motore>,
    /// In pausa per scelta nostra: altrimenti un lettore fermo vuol dire brano finito.
    in_pausa: bool,
    volume: f32,
    /// Le tracce di un .cue suonano solo il loro pezzo del file: posizione e
    /// durata che diamo alla finestra partono dall'inizio del pezzo.
    tratto: Option<Tratto>,
}

fn mtm() -> objc2_foundation::MainThreadMarker {
    objc2_foundation::MainThreadMarker::new().expect("l'audio si comanda dal thread principale")
}

fn tempo(s: f64) -> CMTime {
    CMTime {
        value: (s * 1000.0) as i64,
        timescale: 1000,
        flags: CMTimeFlags::Valid,
        epoch: 0,
    }
}

fn secondi(t: CMTime) -> Option<f64> {
    (t.flags.contains(CMTimeFlags::Valid) && t.timescale > 0).then(|| t.value as f64 / f64::from(t.timescale))
}

impl Audio {
    /// Apre un indirizzo (file:// o di rete) e lo fa partire; con `tratto`
    /// solo quel pezzo del file.
    pub fn suona(&mut self, uri: &str, tratto: Option<Tratto>) -> Result<(), String> {
        self.chiudi();
        self.in_pausa = false;
        self.tratto = tratto;
        let inizio = self.inizio();
        if let Some(p) = percorso(uri) {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&p.to_string_lossy()));
            if let Ok(l) = unsafe { AVAudioPlayer::initWithContentsOfURL_error(AVAudioPlayer::alloc(), &url) } {
                unsafe {
                    l.setMeteringEnabled(true);
                    l.setVolume(self.volume);
                    l.setCurrentTime(inizio);
                }
                if unsafe { l.play() } {
                    self.motore = Some(Motore::File(l));
                    return Ok(());
                }
            }
            // Un formato che AVAudioPlayer non apre: ci prova AVPlayer.
            let l = unsafe { AVPlayer::playerWithURL(&url, mtm()) };
            unsafe {
                l.setVolume(self.volume);
                if inizio > 0.0 {
                    l.seekToTime(tempo(inizio));
                }
                l.play();
            }
            self.motore = Some(Motore::Rete(l));
            return Ok(());
        }
        let url = NSURL::URLWithString(&NSString::from_str(uri)).ok_or_else(|| format!("indirizzo non valido: {uri}"))?;
        let l = unsafe { AVPlayer::playerWithURL(&url, mtm()) };
        unsafe {
            l.setVolume(self.volume);
            l.play();
        }
        self.motore = Some(Motore::Rete(l));
        Ok(())
    }

    /// Lascia il file (serve prima di spostarlo nel Cestino).
    pub fn chiudi(&mut self) {
        match self.motore.take() {
            Some(Motore::File(l)) => unsafe { l.stop() },
            Some(Motore::Rete(l)) => unsafe {
                l.pause();
                l.replaceCurrentItemWithPlayerItem(None);
            },
            None => {}
        }
    }

    pub fn aperto(&self) -> bool {
        self.motore.is_some()
    }

    pub fn sta_suonando(&self) -> bool {
        match &self.motore {
            Some(Motore::File(l)) => unsafe { l.isPlaying() },
            Some(Motore::Rete(l)) => (unsafe { l.timeControlStatus() }) != AVPlayerTimeControlStatus::Paused,
            None => false,
        }
    }

    fn inizio(&self) -> f64 {
        self.tratto.map_or(0.0, |t| t.inizio)
    }

    /// La posizione nel file intero, non nel pezzo.
    fn posizione_nel_file(&self) -> f64 {
        match &self.motore {
            Some(Motore::File(l)) => unsafe { l.currentTime() },
            Some(Motore::Rete(l)) => secondi(unsafe { l.currentTime() }).unwrap_or(0.0),
            None => 0.0,
        }
    }

    /// Il brano è arrivato in fondo (per una traccia di .cue: alla fine del suo pezzo).
    pub fn finito(&self) -> bool {
        if self.in_pausa {
            return false;
        }
        if let Some(fine) = self.tratto.and_then(|t| t.fine)
            && self.motore.is_some()
            && self.posizione_nel_file() >= fine
        {
            return true;
        }
        match &self.motore {
            Some(Motore::File(l)) => !unsafe { l.isPlaying() },
            Some(Motore::Rete(l)) => {
                let fermo = unsafe { l.timeControlStatus() } == AVPlayerTimeControlStatus::Paused;
                fermo && self.durata().is_some_and(|d| self.posizione() >= d - 0.5)
            }
            None => false,
        }
    }

    /// Il brano non si può suonare.
    pub fn errore(&self) -> bool {
        match &self.motore {
            Some(Motore::Rete(l)) => unsafe { l.currentItem() }
                .is_some_and(|b| unsafe { b.status() } == AVPlayerItemStatus::Failed),
            _ => false,
        }
    }

    pub fn riprendi(&mut self) {
        self.in_pausa = false;
        match &self.motore {
            Some(Motore::File(l)) => {
                unsafe { l.play() };
            }
            Some(Motore::Rete(l)) => unsafe { l.play() },
            None => {}
        }
    }

    pub fn pausa(&mut self) {
        self.in_pausa = true;
        match &self.motore {
            Some(Motore::File(l)) => unsafe { l.pause() },
            Some(Motore::Rete(l)) => unsafe { l.pause() },
            None => {}
        }
    }

    pub fn volume(&mut self, v: f64) {
        self.volume = v.clamp(0.0, 1.0) as f32;
        match &self.motore {
            Some(Motore::File(l)) => unsafe { l.setVolume(self.volume) },
            Some(Motore::Rete(l)) => unsafe { l.setVolume(self.volume) },
            None => {}
        }
    }

    /// Secondi dall'inizio del brano (o del pezzo, per una traccia di .cue).
    pub fn posizione(&self) -> f64 {
        (self.posizione_nel_file() - self.inizio()).max(0.0)
    }

    /// `None` se non si sa (o non esiste, come per le radio).
    pub fn durata(&self) -> Option<f64> {
        let d = match &self.motore {
            Some(Motore::File(l)) => Some(unsafe { l.duration() }),
            Some(Motore::Rete(l)) => unsafe { l.currentItem() }.and_then(|b| secondi(unsafe { b.duration() })),
            None => None,
        };
        let d = d.filter(|s| s.is_finite() && *s > 0.0);
        match self.tratto {
            Some(Tratto { inizio, fine: Some(fine) }) => Some(fine - inizio),
            Some(Tratto { inizio, fine: None }) => d.map(|d| d - inizio),
            None => d,
        }
        .filter(|s| *s > 0.0)
    }

    /// Salta a `s` secondi dall'inizio del brano (o del pezzo).
    pub fn vai_a(&self, s: f64) {
        let s = s.max(0.0) + self.inizio();
        match &self.motore {
            Some(Motore::File(l)) => unsafe { l.setCurrentTime(s) },
            Some(Motore::Rete(l)) => unsafe { l.seekToTime(tempo(s)) },
            None => {}
        }
    }

    /// Picco e media di ogni canale, in decibel (0 = massimo); solo per i file.
    pub fn livelli(&self) -> Option<[(f64, f64); 2]> {
        let Some(Motore::File(l)) = &self.motore else { return None };
        unsafe {
            if !l.isPlaying() {
                return None;
            }
            l.updateMeters();
            let n = l.numberOfChannels().max(1);
            let canale = |c: usize| {
                let c = c.min(n - 1);
                (f64::from(l.averagePowerForChannel(c)), f64::from(l.peakPowerForChannel(c)))
            };
            Some([canale(0), canale(1)])
        }
    }

    pub fn decodificato(&self) -> Decodificato {
        let Some(Motore::File(l)) = &self.motore else { return Decodificato::default() };
        let formato = unsafe { l.format() };
        Decodificato {
            frequenza: Some(unsafe { formato.sampleRate() } as i32).filter(|f| *f > 0),
            canali: Some(unsafe { formato.channelCount() } as i32).filter(|c| *c > 0),
        }
    }
}
