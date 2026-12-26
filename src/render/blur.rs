//! A blur of our own over what Windows already blurs behind the glass, as
//! strong as the settings say: a Direct2D Gaussian blur described the way the
//! compositor takes effects.

use windows::Foundation::{IPropertyValue, PropertyValue};
use windows::Graphics::Effects::{IGraphicsEffect, IGraphicsEffect_Impl, IGraphicsEffectSource, IGraphicsEffectSource_Impl};
use windows::UI::Composition::{CompositionBrush, CompositionEffectSourceParameter, Compositor};
use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL};
use windows::Win32::Graphics::Direct2D::CLSID_D2D1GaussianBlur;
use windows::Win32::System::WinRT::Graphics::Direct2D::{GRAPHICS_EFFECT_PROPERTY_MAPPING, IGraphicsEffectD2D1Interop, IGraphicsEffectD2D1Interop_Impl};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

/// The blur's spread at the strongest setting (DIP).
const MOST: f32 = 60.0;
/// Edges are clamped, so they don't darken.
const BORDER_HARD: u32 = 1;
const BALANCED: u32 = 1;
const SOURCE: &str = "behind";

/// The standard deviation for `strength`, 0 to 100.
pub fn spread(strength: f32) -> f32 {
    strength.clamp(0.0, 100.0) / 100.0 * MOST
}

/// The effect's source. The compositor expects the same object every time it
/// asks, and the parameter Windows makes is free of any thread.
struct Held(IGraphicsEffectSource);

// SAFETY: `CompositionEffectSourceParameter` is an agile object.
unsafe impl Send for Held {}
unsafe impl Sync for Held {}

#[implement(IGraphicsEffect, IGraphicsEffectSource, IGraphicsEffectD2D1Interop)]
struct Blur {
    source: Held,
    spread: f32,
}

impl IGraphicsEffectSource_Impl for Blur_Impl {}

impl IGraphicsEffect_Impl for Blur_Impl {
    fn Name(&self) -> Result<HSTRING> {
        eprintln!("TRACE fn Name(");
        Ok(HSTRING::from("blur"))
    }

    fn SetName(&self, _name: &HSTRING) -> Result<()> {
        eprintln!("TRACE fn SetName(");
        Ok(())
    }
}

impl IGraphicsEffectD2D1Interop_Impl for Blur_Impl {
    fn GetEffectId(&self) -> Result<GUID> {
        eprintln!("TRACE fn GetEffectId(");
        Ok(CLSID_D2D1GaussianBlur)
    }

    fn GetNamedPropertyMapping(&self, _name: &PCWSTR, _index: *mut u32, _mapping: *mut GRAPHICS_EFFECT_PROPERTY_MAPPING) -> Result<()> {
        eprintln!("TRACE fn GetNamedPropertyMapping(");
        Err(E_NOTIMPL.into())
    }

    fn GetPropertyCount(&self) -> Result<u32> {
        eprintln!("TRACE fn GetPropertyCount(");
        Ok(3)
    }

    fn GetProperty(&self, index: u32) -> Result<IPropertyValue> {
        eprintln!("TRACE fn GetProperty(");
        match index {
            0 => PropertyValue::CreateSingle(self.spread),
            1 => PropertyValue::CreateUInt32(BALANCED),
            2 => PropertyValue::CreateUInt32(BORDER_HARD),
            _ => Err(E_INVALIDARG.into()),
        }?
        .cast()
    }

    fn GetSource(&self, index: u32) -> Result<IGraphicsEffectSource> {
        eprintln!("TRACE fn GetSource(");
        if index != 0 {
            return Err(E_INVALIDARG.into());
        }
        Ok(self.source.0.clone())
    }

    fn GetSourceCount(&self) -> Result<u32> {
        eprintln!("TRACE fn GetSourceCount(");
        Ok(1)
    }
}

/// `behind`, blurred by `strength` (0 to 100) more.
pub fn blurred(c: &Compositor, behind: &CompositionBrush, strength: f32) -> Result<CompositionBrush> {
    let source: IGraphicsEffectSource = CompositionEffectSourceParameter::Create(&HSTRING::from(SOURCE))?.cast()?;
    let effect: IGraphicsEffect = Blur { source: Held(source), spread: spread(strength) }.into();
    eprintln!("TRACE factory");
    let brush = c.CreateEffectFactory(&effect)?.CreateBrush()?;
    eprintln!("TRACE step");
    brush.SetSourceParameter(&HSTRING::from(SOURCE), behind)?;
    eprintln!("TRACE step");
    brush.cast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compositor_takes_the_blur() {
        assert_eq!((spread(0.0), spread(50.0), spread(200.0)), (0.0, 30.0, 60.0));
        let _queue = crate::ui_thread().unwrap();
        eprintln!("TRACE after let _queue");
        let c = Compositor::new().unwrap();
        eprintln!("TRACE after let c");
        let behind: CompositionBrush = c.CreateHostBackdropBrush().unwrap().cast().unwrap();
        eprintln!("TRACE after let behind: CompositionBrush");
        blurred(&c, &behind, 40.0).unwrap();
        eprintln!("TRACE after blurred");
    }
}
