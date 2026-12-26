// SPDX-License-Identifier: MIT OR Apache-2.0
// Copyright (c) 2026 hushmic

//! The window where there is no OpenGL. Windows has it only from a graphics
//! driver, which a virtual machine, a remote session or a computer that was
//! just set up may not have ([`driver_has_opengl`]). This is eframe's loop
//! for a single window, with a picture the processor draws ([`Raster`]).

use super::raster::Raster;
use super::{frame, App};
use eframe::egui::{self, ViewportCommand, ViewportEvent, ViewportId, ViewportInfo};
use eframe::{Error, UserEvent};
use egui_winit::accesskit_winit;
use std::ops::Range;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_CLOAK};
use windows_sys::Win32::Graphics::Gdi::{
    GetDC, GetUpdateRect, ReleaseDC, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER,
    DIB_RGB_COLORS,
};
use windows_sys::Win32::Graphics::OpenGL::{
    DescribePixelFormat, PFD_GENERIC_FORMAT, PFD_SUPPORT_OPENGL, PIXELFORMATDESCRIPTOR,
};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

/// No two frames closer than this: nothing else holds the loop back.
const FRAME: Duration = Duration::from_micros(16_667);
/// The largest picture egui may keep its letters in.
const LARGEST_TEXTURE: usize = 8192;

/// Open the window with the page `open` makes, and stay until it closes.
pub fn run(
    viewport: egui::ViewportBuilder,
    open: impl FnOnce(&egui::Context, &Window) -> App,
) -> Result<(), Error> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let mut software = Software {
        proxy: event_loop.create_proxy(),
        open: Some((viewport, open)),
        up: None,
        next: None,
        result: Ok(()),
    };
    event_loop.run_app(&mut software)?;
    software.result
}

struct Software<O> {
    proxy: EventLoopProxy<UserEvent>,
    open: Option<(egui::ViewportBuilder, O)>,
    up: Option<Up>,
    /// When the page wants to be drawn again.
    next: Option<Instant>,
    result: Result<(), Error>,
}

impl<O> Software<O> {
    fn wake(&mut self, at: Instant) {
        self.next = Some(self.next.map_or(at, |next| next.min(at)));
    }

    fn paint(&mut self, event_loop: &ActiveEventLoop) {
        if self.up.as_mut().is_some_and(|up| up.paint().is_break()) {
            // the window goes while the loop still runs
            self.up = None;
            event_loop.exit();
        }
    }

    /// Ask for the frame that is due, or sleep until one is.
    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        let Some(up) = &self.up else {
            return;
        };
        let due = self.next.map(|next| next.max(up.painted + FRAME));
        event_loop.set_control_flow(match due {
            Some(due) if due > Instant::now() => ControlFlow::WaitUntil(due),
            Some(_) => {
                self.next = None;
                up.window.request_redraw();
                ControlFlow::Wait
            }
            None => ControlFlow::Wait,
        });
    }
}

impl<O: FnOnce(&egui::Context, &Window) -> App> ApplicationHandler<UserEvent> for Software<O> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((viewport, open)) = self.open.take() else {
            return;
        };
        match Up::new(event_loop, self.proxy.clone(), viewport, open) {
            Ok(up) => {
                self.up = Some(up);
                self.paint(event_loop);
                self.settle(event_loop);
            }
            Err(e) => {
                self.result = Err(e);
                event_loop.exit();
            }
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, _: StartCause) {
        self.settle(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        let Some(up) = &mut self.up else {
            return;
        };
        match event {
            UserEvent::RequestRepaint {
                when,
                cumulative_pass_nr: asked,
                ..
            } => {
                // an older one was answered with the last frame
                let pass = up.ctx.cumulative_pass_nr();
                if pass == asked || pass == asked + 1 {
                    self.wake(when);
                }
            }
            UserEvent::AccessKitActionRequest(event) => match event.window_event {
                accesskit_winit::WindowEvent::InitialTreeRequested => {
                    up.ctx.enable_accesskit();
                    self.paint(event_loop);
                }
                accesskit_winit::WindowEvent::ActionRequested(request) => {
                    up.input.on_accesskit_action_request(request);
                    self.wake(Instant::now());
                }
                accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                    up.ctx.disable_accesskit();
                }
            },
        }
        self.settle(event_loop);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(up) = &mut self.up else {
            return;
        };
        if event == WindowEvent::RedrawRequested {
            self.paint(event_loop);
            return self.settle(event_loop);
        }
        if event == WindowEvent::CloseRequested {
            up.info.events.push(ViewportEvent::Close);
            up.ctx.request_repaint();
        }
        if up.input.on_window_event(&up.window, &event).repaint {
            match event {
                // While its border is dragged the window has to show the new
                // size before the next one comes. Without a size it went to
                // the taskbar.
                WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                    self.paint(event_loop);
                }
                _ => self.wake(Instant::now()),
            }
        }
        self.settle(event_loop);
    }
}

/// The open window.
struct Up {
    window: Window,
    ctx: egui::Context,
    input: egui_winit::State,
    info: ViewportInfo,
    app: App,
    raster: Raster,
    since: Instant,
    /// When the last frame began.
    painted: Instant,
    shown: bool,
}

impl Up {
    fn new(
        event_loop: &ActiveEventLoop,
        proxy: EventLoopProxy<UserEvent>,
        viewport: egui::ViewportBuilder,
        open: impl FnOnce(&egui::Context, &Window) -> App,
    ) -> Result<Up, Error> {
        let ctx = egui::Context::default();
        // as in eframe
        ctx.options_mut(|o| o.max_passes = 2.try_into().unwrap());
        let window = egui_winit::create_window(&ctx, event_loop, &viewport.with_visible(false))?;
        let mut info = ViewportInfo::default();
        egui_winit::update_viewport_info(&mut info, &ctx, &window, true);
        // asked first: the context is locked while it is changed
        let scale = egui_winit::pixels_per_point(&ctx, &window);
        ctx.input_mut(|i| {
            i.raw.viewports.insert(ViewportId::ROOT, info.clone());
            i.pixels_per_point = scale;
        });
        ctx.set_request_repaint_callback({
            let proxy = proxy.clone();
            move |info| {
                let _ = proxy.send_event(UserEvent::RequestRepaint {
                    viewport_id: info.viewport_id,
                    when: Instant::now() + info.delay,
                    cumulative_pass_nr: info.current_cumulative_pass_nr,
                });
            }
        });
        let mut input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            event_loop,
            Some(window.scale_factor() as f32),
            event_loop.system_theme(),
            Some(LARGEST_TEXTURE),
        );
        input.init_accesskit(event_loop, &window, proxy);
        let app = open(&ctx, &window);
        Ok(Up {
            window,
            ctx,
            input,
            info,
            app,
            raster: Raster::new(),
            since: Instant::now(),
            painted: Instant::now(),
            shown: false,
        })
    }

    /// Run the page and show what it draws. Breaks once the window is to
    /// close.
    fn paint(&mut self) -> std::ops::ControlFlow<()> {
        self.painted = Instant::now();
        egui_winit::update_viewport_info(&mut self.info, &self.ctx, &self.window, false);
        let mut input = self.input.take_egui_input(&self.window);
        input.time = Some(self.since.elapsed().as_secs_f64());
        input.viewports = [(ViewportId::ROOT, self.info.clone())]
            .into_iter()
            .collect();
        self.app.drops.feed(&mut input);
        let out = self.ctx.run(input, |ctx| self.app.frame(ctx, &self.window));
        let closing = self.info.close_requested();
        self.info.events.clear();
        self.input
            .handle_platform_output(&self.window, out.platform_output);

        let shapes = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        let size: [u32; 2] = self.window.inner_size().into();
        let rows = self.raster.draw(
            size.map(|n| n as usize),
            out.pixels_per_point,
            &shapes,
            &out.textures_delta,
        );
        self.show(rows);

        let commands = out
            .viewport_output
            .into_values()
            .flat_map(|output| output.commands)
            .collect::<Vec<_>>();
        if closing && !commands.contains(&ViewportCommand::CancelClose) {
            return std::ops::ControlFlow::Break(());
        }
        egui_winit::process_viewport_commands(
            &self.ctx,
            &mut self.info,
            commands,
            &self.window,
            &mut Vec::new(),
        );
        std::ops::ControlFlow::Continue(())
    }

    fn show(&mut self, rows: Vec<Range<usize>>) {
        let Some(hwnd) = frame::handle(&self.window) else {
            return;
        };
        let all = 0..self.raster.size()[1];
        let all = std::slice::from_ref(&all);
        if !self.shown {
            // Held back until its first picture is there: an empty window
            // would flash up white.
            hold(hwnd, true);
            self.window.set_visible(true);
            put(hwnd, &self.raster, all);
            hold(hwnd, false);
            self.shown = true;
            return;
        }
        // SAFETY: a plain question about the live window of this thread.
        let lost = unsafe { GetUpdateRect(hwnd, null_mut(), 0) } != 0;
        put(hwnd, &self.raster, if lost { all } else { &rows });
    }
}

/// Whether a graphics driver does OpenGL here. Windows alone only has
/// version 1.1, which can't draw the pages.
pub fn driver_has_opengl() -> bool {
    let size = size_of::<PIXELFORMATDESCRIPTOR>() as u32;
    // SAFETY: the screen's drawing surface, only asked and given back; each
    // format is written into a struct of the size said.
    unsafe {
        let screen = GetDC(null_mut());
        let formats = DescribePixelFormat(screen, 1, 0, null_mut());
        let has = (1..=formats).any(|i| {
            let mut format = std::mem::zeroed::<PIXELFORMATDESCRIPTOR>();
            DescribePixelFormat(screen, i, size, &mut format) != 0
                && format.dwFlags & PFD_SUPPORT_OPENGL != 0
                && format.dwFlags & PFD_GENERIC_FORMAT == 0
        });
        ReleaseDC(null_mut(), screen);
        has
    }
}

/// Keep the window off the screen, although it is open.
fn hold(hwnd: HWND, on: bool) {
    let on = i32::from(on);
    // SAFETY: a plain call on the live window of this thread; the value is
    // a BOOL.
    unsafe {
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_CLOAK as u32,
            (&raw const on).cast(),
            size_of_val(&on) as u32,
        )
    };
}

/// Put some rows of the picture into the window.
fn put(hwnd: HWND, raster: &Raster, rows: &[Range<usize>]) {
    let width = raster.size()[0] as u32;
    // SAFETY: the window's own drawing surface, given back below.
    let dc = unsafe { GetDC(hwnd) };
    if dc.is_null() {
        return;
    }
    for rows in rows.iter().filter(|rows| !rows.is_empty()) {
        let height = rows.len() as u32;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // the top row first
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let px = raster.rows(rows.clone());
        // SAFETY: `px` holds `height` rows of `width` pixels of four bytes,
        // as `info` says.
        unsafe {
            SetDIBitsToDevice(
                dc,
                0,
                rows.start as i32,
                width,
                height,
                0,
                0,
                0,
                height,
                px.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            )
        };
    }
    // SAFETY: the surface from above.
    unsafe { ReleaseDC(hwnd, dc) };
}
