//! Il VU meter: due barre a tacche, sinistro e destro, con il segno del picco, come su GNOME.

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSBezierPath, NSColor, NSView};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
use rustabile_nucleo::livelli::{Canale, TACCHE, colore, frazione};

pub const LARGA: f64 = 12.9;
pub const ALTA: f64 = 6.0;
pub const SPAZIO: f64 = 1.5;

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustabileVu"]
    #[ivars = RefCell<[Canale; 2]>]
    pub struct Vu;

    impl Vu {
        #[unsafe(method(isFlipped))]
        fn ribaltata(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn disegna(&self, _: NSRect) {
            let canali = *self.ivars().borrow();
            for (riga, canale) in canali.iter().enumerate() {
                let (accese, picco) = (canale.accese(), canale.tacca_picco());
                for i in 0..TACCHE {
                    let (r, g, b) = colore(i);
                    // Le tacche spente si intravedono appena.
                    let acceso = i < accese || (picco > 0 && i + 1 == picco);
                    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, if acceso { 1.0 } else { 0.13 }).setFill();
                    let x = f64::from(i) * (LARGA + SPAZIO);
                    let y = riga as f64 * (ALTA + 2.0);
                    NSBezierPath::fillRect(NSRect::new(NSPoint::new(x, y), NSSize::new(LARGA, ALTA)));
                }
            }
        }
    }
);

impl Vu {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::new([Canale::default(); 2]));
        unsafe { msg_send![super(this), init] }
    }

    pub fn larghezza() -> f64 {
        f64::from(TACCHE) * (LARGA + SPAZIO) - SPAZIO
    }

    /// Un passo: i livelli in decibel (media, picco) se suona un file, altrimenti le barre scendono.
    pub fn passo(&self, livelli: Option<[(f64, f64); 2]>) {
        let prima = {
            let c = self.ivars().borrow();
            [c[0].accese(), c[0].tacca_picco(), c[1].accese(), c[1].tacca_picco()]
        };
        {
            let mut c = self.ivars().borrow_mut();
            for (i, canale) in c.iter_mut().enumerate() {
                match livelli {
                    Some(l) => canale.muovi(frazione(l[i].0), frazione(l[i].1)),
                    None => canale.muovi(0.0, 0.0),
                }
            }
        }
        let dopo = {
            let c = self.ivars().borrow();
            [c[0].accese(), c[0].tacca_picco(), c[1].accese(), c[1].tacca_picco()]
        };
        if prima != dopo {
            self.setNeedsDisplay(true);
        }
    }

    pub fn azzera(&self) {
        *self.ivars().borrow_mut() = [Canale::default(); 2];
        self.setNeedsDisplay(true);
    }
}
