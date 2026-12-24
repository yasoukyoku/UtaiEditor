// SPDX-License-Identifier: GPL-3.0-or-later
//! Pictures of one window, as the window manager of Windows composes it (Windows.Graphics.Capture). A window behind others
//! is whole there too. Nothing else of the screen is ever in a picture.
use crate::{
    Failure,
    frames::{Frame, Insets, Rect, Size},
};
use windows::{
    Graphics::{
        Capture::{
            Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
            GraphicsCaptureSession,
        },
        DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
        SizeInt32,
    },
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP},
            Direct3D11::{
                D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
                D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::IDXGIDevice,
        },
        System::WinRT::{
            Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
            Graphics::Capture::IGraphicsCaptureItemInterop,
        },
    },
    core::{Error, Interface, factory},
};

/// One is held as the newest picture, and the others take the next ones.
const BUFFERS: i32 = 3;

fn failed(call: &'static str) -> impl Fn(Error) -> Failure {
    move |error| Failure {
        call,
        number: error.code().0 as u32,
    }
}

/// Copies a part of a picture from the graphics card.
pub struct Reader {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
}
impl Reader {
    /// A machine without a graphics card gets the one that Windows computes.
    pub fn new() -> Result<Self, Failure> {
        Self::on(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Self::on(D3D_DRIVER_TYPE_WARP))
    }
    fn on(driver: D3D_DRIVER_TYPE) -> Result<Self, Failure> {
        let (mut device, mut context) = (None, None);
        // SAFETY: Writable places for both interfaces, which own what they get.
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(failed("D3D11CreateDevice"))?;
        match (device, context) {
            (Some(device), Some(context)) => Ok(Self { device, context }),
            _ => Err(Failure {
                call: "D3D11CreateDevice",
                number: 0,
            }),
        }
    }
    /// The same device for the interfaces that take pictures.
    fn for_capture(&self) -> Result<IDirect3DDevice, Failure> {
        let device: IDXGIDevice = self.device.cast().map_err(failed("IDXGIDevice"))?;
        // SAFETY: A live device.
        unsafe { CreateDirect3D11DeviceFromDXGIDevice(&device) }
            .and_then(|device| device.cast())
            .map_err(failed("CreateDirect3D11DeviceFromDXGIDevice"))
    }
    /// `part` gives the wanted part of a surface of this size, which must lie inside it.
    fn read(
        &self,
        texture: &ID3D11Texture2D,
        part: impl FnOnce(Size) -> Option<Rect>,
    ) -> Result<Option<Frame>, Failure> {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: A live texture and a writable description.
        unsafe { texture.GetDesc(&mut description) };
        let surface = Size {
            width: description.Width as i32,
            height: description.Height as i32,
        };
        let Some(area) = part(surface) else {
            return Ok(None);
        };
        let size = area.size();
        let wanted = D3D11_TEXTURE2D_DESC {
            Width: size.width as u32,
            Height: size.height as u32,
            MipLevels: 1,
            ArraySize: 1,
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..description
        };
        let mut copy = None;
        // SAFETY: A complete description and a writable place for the interface.
        unsafe {
            self.device
                .CreateTexture2D(&wanted, None, Some(&mut copy))
                .map_err(failed("CreateTexture2D"))?;
        }
        let copy: ID3D11Texture2D = copy.ok_or(Failure {
            call: "CreateTexture2D",
            number: 0,
        })?;
        let from = D3D11_BOX {
            left: area.left as u32,
            top: area.top as u32,
            front: 0,
            right: area.right as u32,
            bottom: area.bottom as u32,
            back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: Both textures live on this device and have one format, and the box is inside the first and as large as the
        // second. The memory is read before it is given back; each row has at least as many pixels as the copy is wide.
        let pixels = unsafe {
            self.context
                .CopySubresourceRegion(&copy, 0, 0, 0, 0, texture, 0, Some(&from));
            self.context
                .Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(failed("ID3D11DeviceContext::Map"))?;
            let mut pixels = Vec::with_capacity((size.width * size.height) as usize);
            for row in 0..size.height as usize {
                let row = mapped.pData.byte_add(row * mapped.RowPitch as usize);
                let row = std::slice::from_raw_parts(row.cast::<u32>(), size.width as usize);
                pixels.extend_from_slice(row);
            }
            self.context.Unmap(&copy, 0);
            pixels
        };
        Ok(Some(Frame { size, pixels }))
    }
}

/// Takes pictures of a window as long as it lives. Windows draws a yellow border around the window meanwhile; without that
/// border it would ask the user first.
pub struct Capture {
    device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    size: SizeInt32,
    newest: Option<Direct3D11CaptureFrame>,
}
impl Capture {
    pub fn start(reader: &Reader, window: isize) -> Result<Self, Failure> {
        let device = reader.for_capture()?;
        let items = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(failed("IGraphicsCaptureItemInterop"))?;
        // SAFETY: Fails for a window that is gone.
        let item: GraphicsCaptureItem = unsafe { items.CreateForWindow(HWND(window as _)) }
            .map_err(failed("IGraphicsCaptureItemInterop::CreateForWindow"))?;
        let mut size = item.Size().map_err(failed("GraphicsCaptureItem::Size"))?;
        // A window that has not been composed yet has none. The first picture brings the right one.
        size.Width = size.Width.max(1);
        size.Height = size.Height.max(1);
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, BUFFERS, size)
            .map_err(failed("Direct3D11CaptureFramePool::CreateFreeThreaded"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(failed("CreateCaptureSession"))?;
        // A mouse over the window would make new pictures of a page that stands still. Where this cannot be set, that
        // control shows it.
        let _ = session.SetIsCursorCaptureEnabled(false);
        session
            .StartCapture()
            .map_err(failed("GraphicsCaptureSession::StartCapture"))?;
        Ok(Self {
            device,
            pool,
            session,
            size,
            newest: None,
        })
    }
    /// Keeps only the newest picture. Windows gives no new ones while every buffer holds an old one, so this is called all
    /// the time.
    pub fn drain(&mut self) -> Result<(), Failure> {
        loop {
            match self.pool.TryGetNextFrame() {
                Ok(frame) => {
                    if let Some(old) = self.newest.replace(frame) {
                        let _ = old.Close();
                    }
                }
                // No picture is no failure.
                Err(error) if error.code().is_ok() => return Ok(()),
                Err(error) => return Err(failed("TryGetNextFrame")(error)),
            }
        }
    }
    /// The judged part of the newest picture since the last call, and the size of the window in it.
    pub fn take(
        &mut self,
        reader: &Reader,
        insets: Insets,
    ) -> Result<Option<(Option<Frame>, Size)>, Failure> {
        self.drain()?;
        let Some(taken) = self.newest.take() else {
            return Ok(None);
        };
        let content = taken.ContentSize().map_err(failed("ContentSize"))?;
        let access: IDirect3DDxgiInterfaceAccess = taken
            .Surface()
            .and_then(|surface| surface.cast())
            .map_err(failed("Direct3D11CaptureFrame::Surface"))?;
        // SAFETY: The surface of a picture is a texture of the device that the pool was made for.
        let texture: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(failed("GetInterface"))?;
        let size = Size {
            width: content.Width,
            height: content.Height,
        };
        let frame = reader.read(&texture, |surface| insets.judged(size, surface))?;
        let _ = taken.Close();
        if content != self.size && content.Width > 0 && content.Height > 0 {
            let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
            self.pool
                .Recreate(&self.device, format, BUFFERS, content)
                .map_err(failed("Direct3D11CaptureFramePool::Recreate"))?;
            self.size = content;
        }
        Ok(Some((frame, size)))
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::Look;
    use windows::Win32::Graphics::{
        Direct3D11::{D3D11_SUBRESOURCE_DATA, D3D11_USAGE_DEFAULT},
        Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
    };

    /// A surface in which only the 40 x 30 pixels at the top left belong to the window; the rest is black. No window is
    /// needed for it, and no graphics card.
    #[test]
    fn a_small_window_in_a_large_black_surface_is_not_black() {
        let (width, height) = (400, 300);
        let pixels: Vec<u32> = (0..width * height)
            .map(|place| {
                let (x, y) = (place % width, place / width);
                if x < 40 && y < 30 {
                    0xFF00_0100 + (y << 8) + x
                } else {
                    0
                }
            })
            .collect();
        let reader = Reader::on(D3D_DRIVER_TYPE_WARP).unwrap();
        let description = D3D11_TEXTURE2D_DESC {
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
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: A complete description, its pixels, and a writable place for the interface.
        unsafe {
            reader
                .device
                .CreateTexture2D(&description, Some(&data), Some(&mut texture))
                .unwrap();
        }
        let texture = texture.unwrap();

        let content = Size {
            width: 40,
            height: 30,
        };
        let insets = Insets::default();
        let part = |surface| insets.judged(content, surface);
        let frame = reader.read(&texture, part).unwrap().unwrap();
        let expected = Size {
            width: 24,
            height: 14,
        };
        assert_eq!(frame.size, expected);
        assert_eq!(Look::of(&frame), Look::Good);
        // The first and the last pixel inside the margin: 8, 8 and 31, 21.
        assert_eq!(frame.pixels.first(), Some(&(0xFF00_0100 + (8 << 8) + 8)));
        assert_eq!(frame.pixels.last(), Some(&(0xFF00_0100 + (21 << 8) + 31)));

        // Judged as a whole, the same surface would be black.
        let whole = |surface: Size| {
            Some(Rect {
                right: surface.width,
                bottom: surface.height,
                ..Rect::default()
            })
        };
        let frame = reader.read(&texture, whole).unwrap().unwrap();
        assert_eq!(
            (frame.pixels.len(), Look::of(&frame)),
            (120_000, Look::Black)
        );
        assert_eq!(reader.read(&texture, |_| None), Ok(None));
    }
}
