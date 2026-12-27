//! Pictures of a video. Windows decodes and scales them on the graphics card,
//! then they come back as plain pixels, which the window draws like an image.
use super::{super::image::Bitmap, *};
use windows::{
    Graphics::DirectX::Direct3D11::IDirect3DSurface,
    Win32::{
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::*,
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                IDXGISurface,
            },
        },
        System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface,
    },
    core::{Error, Interface, Result},
};

/// The longest side of a picture, enough for a 4K screen.
const LARGEST: u32 = 3840;

struct Target {
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    staging: ID3D11Texture2D,
    surface: IDirect3DSurface,
    size: (u32, u32),
}

/// Paints the outside of the corners over with one colour.
fn round(pixels: &mut [u8], (width, height): (u32, u32), corner: u32, ground: u32) {
    let corner = corner.min(width / 2).min(height / 2);
    let ground = ground.to_le_bytes();
    let radius = corner as f32;
    for y in 0..corner {
        for x in 0..corner {
            let away = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5);
            let share = (away - radius + 0.5).clamp(0., 1.);
            if share == 0. {
                continue;
            }
            for (x, y) in [
                (x, y),
                (width - 1 - x, y),
                (x, height - 1 - y),
                (width - 1 - x, height - 1 - y),
            ] {
                let at = (y as usize * width as usize + x as usize) * 4;
                for (old, new) in pixels[at..at + 3].iter_mut().zip(ground) {
                    *old = (f32::from(*old) * (1. - share) + f32::from(new) * share) as u8;
                }
            }
        }
    }
}

// Direct3D 11 objects are free threaded, and the lock around Frame lets one
// thread at a time reach the context.
unsafe impl Send for Target {}
unsafe impl Send for Frame {}

#[derive(Default)]
pub(super) struct Frame {
    size: (u32, u32),
    corner: u32,
    ground: u32,
    device: Option<(ID3D11Device, ID3D11DeviceContext)>,
    target: Option<Target>,
    bitmap: Option<Bitmap>,
}

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut last = Error::empty();
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let (mut device, mut context) = (None, None);
        match unsafe {
            D3D11CreateDevice(
                None,
                driver,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        } {
            Ok(()) => {
                if let (Some(device), Some(context)) = (device, context) {
                    // The player uses the device from its own threads.
                    let lock: ID3D11Multithread = device.cast()?;
                    let _ = unsafe { lock.SetMultithreadProtected(true) };
                    return Ok((device, context));
                }
            }
            Err(error) => last = error,
        }
    }
    Err(last)
}

impl Target {
    fn new(
        (device, context): &(ID3D11Device, ID3D11DeviceContext),
        (width, height): (u32, u32),
    ) -> Result<Self> {
        let shown = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            ..Default::default()
        };
        let read = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..shown
        };
        let texture = |desc: &D3D11_TEXTURE2D_DESC| {
            let mut out = None;
            unsafe { device.CreateTexture2D(desc, None, Some(&mut out)) }?;
            out.ok_or_else(Error::empty)
        };
        let (texture, staging) = (texture(&shown)?, texture(&read)?);
        let surface: IDXGISurface = texture.cast()?;
        Ok(Self {
            context: context.clone(),
            surface: unsafe { CreateDirect3D11SurfaceFromDXGISurface(&surface) }?.cast()?,
            texture,
            staging,
            size: (width, height),
        })
    }
}

impl Frame {
    /// Tells whether the pictures so far had another size.
    pub fn fit(&mut self, width: u32, height: u32, corner: u32, ground: u32) -> bool {
        (self.corner, self.ground) = (corner, ground);
        let longest = width.max(height).max(1);
        let scale = |side: u32| {
            let side = if longest > LARGEST {
                (u64::from(side) * u64::from(LARGEST) / u64::from(longest)) as u32
            } else {
                side
            };
            side.max(1)
        };
        let size = (scale(width), scale(height));
        std::mem::replace(&mut self.size, size) != size
    }

    pub fn bitmap(&self) -> Option<&Bitmap> {
        self.bitmap.as_ref()
    }

    /// The same moment in another size, without round corners. What the window
    /// shows stays as it is.
    pub fn whole(&mut self, player: &MediaPlayer, (width, height): (u32, u32)) -> Result<Bitmap> {
        let (size, corner, ground) = (self.size, self.corner, self.ground);
        let shown = (self.target.take(), self.bitmap.take());
        self.fit(width, height, 0, 0);
        let taken = self.receive(player);
        let whole = self.bitmap.take();
        (self.size, self.corner, self.ground) = (size, corner, ground);
        (self.target, self.bitmap) = shown;
        taken?;
        let mut whole = whole.ok_or_else(Error::empty)?;
        for pixel in whole.pixels.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
        Ok(whole)
    }

    pub fn receive(&mut self, player: &MediaPlayer) -> Result<()> {
        if self.size.0 == 0 {
            // Nobody has asked for a size yet. `fit` fetches this picture.
            return Ok(());
        }
        if self.target.as_ref().is_none_or(|t| t.size != self.size) {
            if self.device.is_none() {
                self.device = Some(device()?);
            }
            let device = self.device.as_ref().ok_or_else(Error::empty)?;
            self.target = Some(Target::new(device, self.size)?);
        }
        let Some(t) = &self.target else {
            return Ok(());
        };
        let (width, height) = t.size;
        player.CopyFrameToVideoSurface(&t.surface)?;
        let row = width as usize * 4;
        let mut pixels = match self.bitmap.take() {
            Some(old) => old.pixels,
            None => Vec::new(),
        };
        pixels.resize(row * height as usize, 0);
        unsafe {
            t.context.CopyResource(&t.staging, &t.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            t.context
                .Map(&t.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for (y, line) in pixels.chunks_exact_mut(row).enumerate() {
                // Every mapped row has at least `row` readable bytes.
                let from = map.pData.cast::<u8>().add(y * map.RowPitch as usize);
                line.copy_from_slice(std::slice::from_raw_parts(from, row));
            }
            t.context.Unmap(&t.staging, 0);
        }
        round(&mut pixels, t.size, self.corner, self.ground);
        self.bitmap = Some(Bitmap {
            source: t.size,
            width,
            height,
            pixels,
        });
        Ok(())
    }
}
