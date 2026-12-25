// Copyright 2026 The PDFium Authors
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE file.
//
// Ported from PDFium: core/fxge/cfx_renderdevice_unittest.cpp

//! The tests of cfx_renderdevice_unittest.cpp (module `ported`), and tests
//! of what the device asks of its driver (module `calls`), with expectations
//! derived by hand from cfx_renderdevice.cpp.
//!
//! Not ported: the Windows tests (`CFXWindowsRenderDeviceTest.*`,
//! `WindowsEmfPostScriptClipBox`, `WindowsEmfPostScriptClipRgn`) and
//! `DrawNormalTextHugeOrigin`, which goes with the text entry points.

use std::cell::RefCell;
use std::rc::Rc;

use fxcrt::{FloatRect, Matrix, PointF, Rect};

use super::*;
use crate::device::display_list_driver::DisplayListDeviceDriver;
use crate::device::driver::DriverResult;

mod ported {
    use super::*;

    /// `CreateDeviceForBitmap`
    fn create_device_for_bitmap(width: i32, height: i32) -> Option<RenderDevice> {
        let bitmap = DIBitmap::with_size(width, height, DibFormat::Bgra)?;
        RenderDevice::create_for_bitmap(Rc::new(RefCell::new(bitmap)), None, false)
    }

    #[test]
    fn create_with_driver() {
        assert!(RenderDevice::create_with_driver(None).is_none());

        let driver = Box::new(DisplayListDeviceDriver::new(20, 30));
        let driver_ptr = std::ptr::from_ref::<DisplayListDeviceDriver>(&driver).cast::<()>();
        let device = RenderDevice::create_with_driver(Some(driver)).unwrap();
        assert_eq!(
            std::ptr::from_ref(device.get_device_driver()).cast::<()>(),
            driver_ptr
        );
        assert_eq!(device.get_width(), 20);
        assert_eq!(device.get_height(), 30);
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
    }

    #[test]
    fn get_clip_box_default() {
        let device = create_device_for_bitmap(16, 16).unwrap();
        assert_eq!(Rect::new(0, 0, 16, 16), *device.get_clip_box());
    }

    #[test]
    fn get_clip_box_path_fill() {
        // Matrix that transposes and translates by 1 unit on each axis.
        let object_to_device = Matrix::new(0.0, 1.0, 1.0, 0.0, 1.0, -1.0);

        // Fill type cannot be none.
        let fill_options = FillRenderOptions::new(FillType::EvenOdd);

        let mut device = create_device_for_bitmap(16, 16).unwrap();

        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);
        assert!(device.set_clip_path_fill(&path, Some(&object_to_device), &fill_options));

        assert_eq!(Rect::new(5, 1, 13, 13), *device.get_clip_box());
    }

    #[test]
    fn get_clip_box_path_stroke() {
        // Matrix that transposes and translates by 1 unit on each axis.
        let object_to_device = Matrix::new(0.0, 1.0, 1.0, 0.0, 1.0, -1.0);

        // Default line width is 1.
        let graphics_state = GraphStateData::default();

        let mut device = create_device_for_bitmap(16, 16).unwrap();

        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);
        assert!(device.set_clip_path_stroke(&path, Some(&object_to_device), Some(&graphics_state)));

        assert_eq!(Rect::new(4, 0, 14, 14), *device.get_clip_box());
    }

    #[test]
    fn get_clip_box_rect() {
        let mut device = create_device_for_bitmap(16, 16).unwrap();

        assert!(device.set_clip_rect(&Rect::new(2, 4, 14, 12)));

        assert_eq!(Rect::new(2, 4, 14, 12), *device.get_clip_box());
    }

    // Regression test for b/582306045: CheckSimpleLinePath should not trigger
    // float-cast-overflow when path points have large coordinate values.
    #[test]
    fn draw_path_simple_line_large_coordinates() {
        let mut device = create_device_for_bitmap(16, 16).unwrap();

        let mut path = Path::new();
        path.append_point(PointF::new(1e12, 1e12), PathPointType::Move);
        path.append_point(PointF::new(1e12, 1e12 + 10.0), PathPointType::Line);

        let fill_options = FillRenderOptions::new(FillType::Winding);
        assert!(device.draw_path(&path, None, None, 0xFF00_0000, 0, &fill_options));
    }

    #[test]
    fn draw_path_stroke_overflowing_coords() {
        let mut device = create_device_for_bitmap(16, 16).unwrap();

        let mut path = Path::new();
        path.append_line(PointF::new(2.0, 8.0), PointF::new(14.0, 8.0));
        let identity = Matrix::new(1.0, 0.0, 0.0, 1.0, 0.0, 0.0);
        let fill_options = FillRenderOptions::default();

        let mut large_width_state = GraphStateData::default();
        large_width_state.set_line_width(5e7);
        assert!(device.draw_path(
            &path,
            Some(&identity),
            Some(&large_width_state),
            0,
            0xFF00_0000,
            &fill_options
        ));

        large_width_state.set_dash_array(vec![4.0, 2.0]);
        assert!(device.draw_path(
            &path,
            Some(&identity),
            Some(&large_width_state),
            0,
            0xFF00_0000,
            &fill_options
        ));

        let default_state = GraphStateData::default();
        let anisotropic_matrix = Matrix::new(1e-4, 0.0, 0.0, 1e6, 0.0, 0.0);
        assert!(device.draw_path(
            &path,
            Some(&anisotropic_matrix),
            Some(&default_state),
            0,
            0xFF00_0000,
            &fill_options
        ));

        let mut nan_path = Path::new();
        nan_path.append_point(PointF::new(f32::NAN, 0.0), PathPointType::Move);
        nan_path.append_point(PointF::new(10.0, 0.0), PathPointType::Line);
        nan_path.append_point(PointF::new(10.0, 10.0), PathPointType::Line);
        assert!(device.draw_path(
            &nan_path,
            Some(&identity),
            Some(&default_state),
            0xFF00_0000,
            0xFF00_0000,
            &FillRenderOptions::winding_options()
        ));

        assert!(device.set_clip_path_stroke(&path, Some(&identity), Some(&large_width_state)));
    }

    #[test]
    fn get_clip_box_empty() {
        let mut device = create_device_for_bitmap(16, 16).unwrap();

        assert!(device.set_clip_rect(&Rect::new(2, 8, 14, 8)));

        assert!(device.get_clip_box().is_empty());
    }
}

/// What the device asks of its driver. The expected texts were derived by
/// hand from cfx_renderdevice.cpp and the format strings of
/// display_list_device_driver.cpp; nothing here was run against the C++.
mod calls {
    use super::*;

    const GS_DEFAULT: &str = "width=1.0000 cap=butt join=miter miter=10.0000";
    const GS_ZERO: &str = "width=0.0000 cap=butt join=miter miter=10.0000";
    const M: Matrix = Matrix::new(2.0, 0.0, 0.0, 2.0, 10.0, 20.0);
    const M_STR: &str = "[2.0000,0.0000,0.0000,2.0000,10.0000,20.0000]";

    /// What the mock driver says of itself and answers.
    #[derive(Clone, Copy)]
    struct MockConfig {
        get_bits: bool,
        alpha_image: bool,
        blend_mode: bool,
        alpha_output: bool,
        byte_mask_output: bool,
        driver_type: i32,
        fill_rect: bool,
        cosmetic_line: bool,
        clip: bool,
        continuation: bool,
    }

    impl Default for MockConfig {
        /// The answers of the display-list driver.
        fn default() -> Self {
            Self {
                get_bits: false,
                alpha_image: true,
                blend_mode: false,
                alpha_output: true,
                byte_mask_output: false,
                driver_type: 0,
                fill_rect: true,
                cosmetic_line: true,
                clip: true,
                continuation: false,
            }
        }
    }

    struct TestContinuation;

    impl Continuation for TestContinuation {
        fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
            self
        }
    }

    /// A display-list driver that also writes down what the display list
    /// leaves out (knockout, option flags, blend mode, clip rectangle), and
    /// whose capabilities and answers can be chosen.
    struct MockDriver {
        inner: DisplayListDeviceDriver,
        log: Rc<RefCell<String>>,
        config: MockConfig,
    }

    impl MockDriver {
        fn flush(&mut self, extra: &str) {
            let mut log = self.log.borrow_mut();
            log.push_str(&self.inner.display_list());
            log.push_str(extra);
            self.inner.clear_display_list();
        }
    }

    fn flags(options: &FillRenderOptions) -> String {
        let names = [
            (options.adjust_stroke, "adjust_stroke"),
            (options.aliased_path, "aliased_path"),
            (options.full_cover, "full_cover"),
            (options.rect_aa, "rect_aa"),
            (options.stroke, "stroke"),
            (options.stroke_text_mode, "stroke_text_mode"),
            (options.text_mode, "text_mode"),
            (options.zero_area, "zero_area"),
        ];
        names
            .iter()
            .filter(|(set, _)| *set)
            .map(|(_, name)| *name)
            .collect::<Vec<_>>()
            .join(",")
    }

    impl RenderDeviceDriver for MockDriver {
        fn get_device_type(&self) -> DeviceType {
            DeviceType::Display
        }
        fn render_cap_get_bits(&self) -> bool {
            self.config.get_bits
        }
        fn render_cap_alpha_image(&self) -> bool {
            self.config.alpha_image
        }
        fn render_cap_blend_mode(&self) -> bool {
            self.config.blend_mode
        }
        fn render_cap_alpha_output(&self) -> bool {
            self.config.alpha_output
        }
        fn render_cap_byte_mask_output(&self) -> bool {
            self.config.byte_mask_output
        }
        fn get_pixel_width(&self) -> i32 {
            self.inner.get_pixel_width()
        }
        fn get_pixel_height(&self) -> i32 {
            self.inner.get_pixel_height()
        }
        fn get_bits_per_pixel(&self) -> i32 {
            self.inner.get_bits_per_pixel()
        }
        fn clear(&mut self, color: u32) {
            self.inner.clear(color);
            self.flush("");
        }
        fn save_state(&mut self) {
            self.inner.save_state();
            self.flush("");
        }
        fn restore_state(&mut self, keep_saved: bool) {
            self.inner.restore_state(keep_saved);
            self.flush(&format!("  keep_saved={keep_saved}\n"));
        }
        fn set_base_clip(&mut self, rect: &Rect) {
            self.inner.set_base_clip(rect);
            self.flush("");
        }
        fn set_clip_path_fill(
            &mut self,
            path: &Path,
            object2device: Option<&Matrix>,
            fill_options: &FillRenderOptions,
        ) -> bool {
            self.inner
                .set_clip_path_fill(path, object2device, fill_options);
            self.flush("");
            self.config.clip
        }
        fn set_clip_path_stroke(
            &mut self,
            path: &Path,
            object2device: Option<&Matrix>,
            graph_state: Option<&GraphStateData>,
        ) -> bool {
            self.inner
                .set_clip_path_stroke(path, object2device, graph_state);
            self.flush("");
            self.config.clip
        }
        fn draw_path(
            &mut self,
            path: &Path,
            object2device: Option<&Matrix>,
            graph_state: Option<&GraphStateData>,
            fill_color: u32,
            stroke_color: u32,
            group_knockout: bool,
            fill_options: &FillRenderOptions,
        ) -> bool {
            self.inner.draw_path(
                path,
                object2device,
                graph_state,
                fill_color,
                stroke_color,
                group_knockout,
                fill_options,
            );
            let dash =
                graph_state.map_or_else(String::new, |gs| format!(" dash={:?}", gs.dash_array()));
            self.flush(&format!(
                "  knockout={group_knockout} flags={}{dash}\n",
                flags(fill_options)
            ));
            true
        }
        fn fill_rect(&mut self, rect: &Rect, fill_color: u32) -> bool {
            self.inner.fill_rect(rect, fill_color);
            self.flush("");
            self.config.fill_rect
        }
        fn draw_cosmetic_line(
            &mut self,
            pt_move_to: PointF,
            pt_line_to: PointF,
            color: u32,
        ) -> bool {
            self.inner.draw_cosmetic_line(pt_move_to, pt_line_to, color);
            self.flush("");
            self.config.cosmetic_line
        }
        fn get_clip_box(&self) -> Rect {
            self.inner.get_clip_box()
        }
        fn get_dibits(&self, bitmap: &mut DIBitmap, left: i32, top: i32) -> bool {
            self.log.borrow_mut().push_str(&format!(
                "GetDIBits size=[{},{}] bpp={} at=({left},{top})\n",
                bitmap.width(),
                bitmap.height(),
                bitmap.bpp()
            ));
            true
        }
        fn set_dibits(
            &mut self,
            bitmap: &dyn DIBBase,
            color: u32,
            src_rect: &Rect,
            dest_left: i32,
            dest_top: i32,
            blend_type: BlendMode,
        ) -> bool {
            self.inner
                .set_dibits(bitmap, color, src_rect, dest_left, dest_top, blend_type);
            self.flush(&format!("  blend={blend_type:?}\n"));
            true
        }
        fn stretch_dibits(
            &mut self,
            bitmap: &dyn DIBBase,
            color: u32,
            dest_left: i32,
            dest_top: i32,
            dest_width: i32,
            dest_height: i32,
            clip_rect: Option<&Rect>,
            options: &ResampleOptions,
            blend_type: BlendMode,
        ) -> bool {
            self.inner.stretch_dibits(
                bitmap,
                color,
                dest_left,
                dest_top,
                dest_width,
                dest_height,
                clip_rect,
                options,
                blend_type,
            );
            let clip = clip_rect.map_or_else(
                || "none".to_string(),
                |r| format!("[{},{},{},{}]", r.left, r.top, r.right, r.bottom),
            );
            self.flush(&format!(
                "  clip={clip} blend={blend_type:?} options={}\n",
                options.has_any_options()
            ));
            true
        }
        fn start_dibits(
            &mut self,
            bitmap: DibSource,
            alpha: f32,
            color: u32,
            matrix: &Matrix,
            options: &ResampleOptions,
            blend_type: BlendMode,
        ) -> StartResult {
            self.inner
                .start_dibits(bitmap, alpha, color, matrix, options, blend_type);
            self.flush(&format!("  blend={blend_type:?}\n"));
            let continuation: Option<Box<dyn Continuation>> = if self.config.continuation {
                Some(Box::new(TestContinuation))
            } else {
                None
            };
            StartResult::new(DriverResult::Success, continuation)
        }
        fn continue_dibits(
            &mut self,
            continuation: &mut dyn Continuation,
            pause: Option<&mut dyn PauseIndicator>,
        ) -> bool {
            let is_ours = continuation
                .as_any_mut()
                .downcast_mut::<TestContinuation>()
                .is_some();
            self.log.borrow_mut().push_str(&format!(
                "ContinueDIBits ours={is_ours} pause={}\n",
                pause.is_some()
            ));
            true
        }
        fn get_driver_type(&self) -> i32 {
            self.config.driver_type
        }
        fn multiply_alpha(&mut self, alpha: f32) -> bool {
            self.inner.multiply_alpha(alpha);
            self.flush("");
            true
        }
        fn multiply_alpha_mask(&mut self, mask: &DIBitmap) -> bool {
            self.inner.multiply_alpha_mask(mask);
            self.flush("");
            true
        }
    }

    /// A 20x30 device over a mock driver, and the log of the driver.
    fn mock_device(config: MockConfig) -> (RenderDevice, Rc<RefCell<String>>) {
        let log = Rc::new(RefCell::new(String::new()));
        let driver = MockDriver {
            inner: DisplayListDeviceDriver::new(20, 30),
            log: Rc::clone(&log),
            config,
        };
        let device = RenderDevice::create_with_driver(Some(Box::new(driver))).unwrap();
        (device, log)
    }

    /// The log so far, emptied.
    fn take(log: &Rc<RefCell<String>>) -> String {
        std::mem::take(&mut *log.borrow_mut())
    }

    fn line_path(points: &[(f32, f32)]) -> Path {
        let mut path = Path::new();
        for (i, &(x, y)) in points.iter().enumerate() {
            let type_ = if i == 0 {
                PathPointType::Move
            } else {
                PathPointType::Line
            };
            path.append_point(PointF::new(x, y), type_);
        }
        path
    }

    #[test]
    fn create_for_bitmap_keeps_the_bitmap() {
        let bitmap = Rc::new(RefCell::new(
            DIBitmap::with_size(7, 9, DibFormat::Bgra).unwrap(),
        ));
        let device = RenderDevice::create_for_bitmap(Rc::clone(&bitmap), None, false).unwrap();
        assert!(Rc::ptr_eq(&device.get_bitmap().unwrap(), &bitmap));
        assert_eq!(device.get_width(), 7);
        assert_eq!(device.get_height(), 9);
        assert_eq!(device.bpp(), 32);
        assert_eq!(device.get_device_type(), DeviceType::Display);
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 7, 9));

        let (device, _log) = mock_device(MockConfig::default());
        assert!(device.get_bitmap().is_none());
    }

    #[test]
    fn device_info_comes_from_the_driver() {
        let (device, _log) = mock_device(MockConfig {
            get_bits: true,
            alpha_image: false,
            blend_mode: true,
            alpha_output: false,
            byte_mask_output: true,
            ..MockConfig::default()
        });
        assert_eq!(device.get_width(), 20);
        assert_eq!(device.get_height(), 30);
        assert_eq!(device.bpp(), 32);
        assert!(device.render_cap_get_bits());
        assert!(!device.render_cap_alpha_image());
        assert!(device.render_cap_blend_mode());
        assert!(!device.render_cap_soft_clip());
        assert!(!device.render_cap_alpha_output());
        assert!(device.render_cap_bytemask_output());
        assert!(!device.can_use_argb_premul());
        assert!(!device.group_knockout());
        assert_eq!(device.get_device_type(), DeviceType::Display);
        assert_eq!(device.get_device_driver().get_pixel_width(), 20);
    }

    #[test]
    fn get_flip_matrix() {
        assert_eq!(
            RenderDevice::get_flip_matrix(10.0, 20.0, 3.0, 4.0),
            Matrix::new(10.0, 0.0, 0.0, -20.0, 3.0, 24.0)
        );
    }

    #[test]
    fn create_compatible_bitmap_format() {
        let mut dib = DIBitmap::new();
        let (device, _log) = mock_device(MockConfig {
            byte_mask_output: true,
            ..MockConfig::default()
        });
        assert!(device.create_compatible_bitmap(&mut dib, 3, 4));
        assert_eq!(
            (dib.width(), dib.height(), dib.format()),
            (3, 4, DibFormat::Mask8bpp)
        );

        let mut dib = DIBitmap::new();
        let (device, _log) = mock_device(MockConfig::default());
        assert!(device.create_compatible_bitmap(&mut dib, 3, 4));
        assert_eq!(dib.format(), DibFormat::Bgra);

        let mut dib = DIBitmap::new();
        let (device, _log) = mock_device(MockConfig {
            alpha_output: false,
            ..MockConfig::default()
        });
        assert!(device.create_compatible_bitmap(&mut dib, 3, 4));
        assert_eq!(dib.format(), PLATFORM_RGB_FORMAT);

        let mut dib = DIBitmap::new();
        assert!(!device.create_compatible_bitmap(&mut dib, 0, 4));
    }

    #[test]
    fn clear_and_alpha_go_to_the_driver() {
        let (mut device, log) = mock_device(MockConfig::default());
        device.clear(0xff12_3456);
        assert!(device.multiply_alpha(0.5));
        let mask = DIBitmap::with_size(2, 3, DibFormat::Mask8bpp).unwrap();
        assert!(device.multiply_alpha_mask(&mask));
        assert_eq!(
            take(&log),
            "Clear color=0xff123456\nMultiplyAlpha alpha=0.5000\nMultiplyAlphaMask size=[2,3]\n"
        );
    }

    #[test]
    fn clip_box_follows_the_driver() {
        let (mut device, log) = mock_device(MockConfig::default());
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));

        // SetBaseClip does not update the clip box of the device.
        device.set_base_clip(&Rect::new(1, 2, 3, 4));
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
        assert_eq!(take(&log), "SetBaseClip [1,2,3,4]\n");

        // Setting a clip does. (The display-list driver does not clip; its
        // clip box is the base clip.)
        assert!(device.set_clip_rect(&Rect::new(0, 0, 5, 5)));
        assert_eq!(*device.get_clip_box(), Rect::new(1, 2, 3, 4));
        assert_eq!(
            take(&log),
            concat!(
                "SetClip_PathFill rule=winding matrix=none points=[move(0.0000,5.0000) ",
                "line(0.0000,0.0000) line(5.0000,0.0000) line(5.0000,5.0000) line(0.0000,5.0000,close)]\n"
            )
        );

        device.set_base_clip(&Rect::new(5, 6, 7, 8));
        let path = line_path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)]);
        assert!(device.set_clip_path_fill(&path, Some(&M), &FillRenderOptions::even_odd_options()));
        assert_eq!(*device.get_clip_box(), Rect::new(5, 6, 7, 8));

        device.set_base_clip(&Rect::new(9, 10, 11, 12));
        let graph_state = GraphStateData::default();
        assert!(device.set_clip_path_stroke(&path, None, Some(&graph_state)));
        assert_eq!(*device.get_clip_box(), Rect::new(9, 10, 11, 12));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "SetBaseClip [5,6,7,8]\n",
                    "SetClip_PathFill rule=even-odd matrix={m} ",
                    "points=[move(0.0000,0.0000) line(4.0000,0.0000) line(4.0000,4.0000)]\n",
                    "SetBaseClip [9,10,11,12]\n",
                    "SetClip_PathStroke matrix=none ",
                    "points=[move(0.0000,0.0000) line(4.0000,0.0000) line(4.0000,4.0000)]\n"
                ),
                m = M_STR
            )
        );
    }

    #[test]
    fn clip_box_stays_when_the_driver_refuses() {
        let (mut device, _log) = mock_device(MockConfig {
            clip: false,
            ..MockConfig::default()
        });
        device.set_base_clip(&Rect::new(1, 2, 3, 4));
        let path = line_path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)]);
        assert!(!device.set_clip_path_fill(&path, None, &FillRenderOptions::winding_options()));
        assert!(!device.set_clip_path_stroke(&path, None, None));
        assert!(!device.set_clip_rect(&Rect::new(0, 0, 5, 5)));
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
    }

    #[test]
    fn save_and_restore_state() {
        let (mut device, log) = mock_device(MockConfig::default());
        device.save_state();
        device.set_base_clip(&Rect::new(1, 2, 3, 4));
        assert!(device.set_clip_rect(&Rect::new(0, 0, 5, 5)));
        assert_eq!(*device.get_clip_box(), Rect::new(1, 2, 3, 4));
        take(&log);

        // Restoring brings the clip box of the driver back, and the device
        // reads it again.
        device.restore_state(true);
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
        device.set_base_clip(&Rect::new(1, 2, 3, 4));
        device.restore_state(false);
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
        assert_eq!(
            take(&log),
            "RestoreState\n  keep_saved=true\nSetBaseClip [1,2,3,4]\nRestoreState\n  keep_saved=false\n"
        );

        // The device restores once more when it goes away.
        drop(device);
        assert_eq!(take(&log), "RestoreState\n  keep_saved=false\n");
    }

    #[test]
    fn state_restorer() {
        let (mut device, log) = mock_device(MockConfig::default());
        {
            let mut restorer = StateRestorer::new(&mut device);
            restorer.set_base_clip(&Rect::new(1, 2, 3, 4));
            assert!(restorer.set_clip_rect(&Rect::new(0, 0, 5, 5)));
            assert_eq!(*restorer.get_clip_box(), Rect::new(1, 2, 3, 4));
            assert_eq!(restorer.get_width(), 20);
        }
        assert_eq!(*device.get_clip_box(), Rect::new(0, 0, 20, 30));
        assert_eq!(
            take(&log),
            concat!(
                "SaveState\n",
                "SetBaseClip [1,2,3,4]\n",
                "SetClip_PathFill rule=winding matrix=none points=[move(0.0000,5.0000) ",
                "line(0.0000,0.0000) line(5.0000,0.0000) line(5.0000,5.0000) line(0.0000,5.0000,close)]\n",
                "RestoreState\n",
                "  keep_saved=false\n"
            )
        );
    }

    #[test]
    fn draw_path_two_points_is_a_cosmetic_line() {
        let (mut device, log) = mock_device(MockConfig::default());
        let path = line_path(&[(1.0, 2.0), (3.0, 4.0)]);

        // Opaque: the driver draws the line, in device space.
        assert!(device.draw_path(
            &path,
            Some(&M),
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            "DrawCosmeticLine (12.0000,24.0000)->(16.0000,28.0000) color=0xff112233\n"
        );

        // The same without a fill, and with a graph state whose stroke
        // colour is transparent: the fill colour is used all the same.
        let graph_state = GraphStateData::default();
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff11_2233,
            0x00ff_ffff,
            &FillRenderOptions::default()
        ));
        assert_eq!(
            take(&log),
            "DrawCosmeticLine (1.0000,2.0000)->(3.0000,4.0000) color=0xff112233\n"
        );

        // Not opaque: a stroke of width 1 in device space, with the options
        // of the caller.
        device.set_group_knockout(true);
        let options = FillRenderOptions {
            aliased_path: true,
            ..FillRenderOptions::winding_options()
        };
        assert!(device.draw_path(&path, Some(&M), None, 0x8011_2233, 0, &options));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0x80112233 rule=winding stroke_state=[{gs}] matrix=none ",
                    "points=[move(12.0000,24.0000) line(16.0000,28.0000)]\n",
                    "  knockout=true flags=aliased_path dash=[]\n"
                ),
                gs = GS_DEFAULT
            )
        );
    }

    #[test]
    fn draw_path_cosmetic_line_refused_by_the_driver() {
        let (mut device, log) = mock_device(MockConfig {
            cosmetic_line: false,
            ..MockConfig::default()
        });
        let path = line_path(&[(1.0, 2.0), (3.0, 4.0)]);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawCosmeticLine (1.0000,2.0000)->(3.0000,4.0000) color=0xff112233\n",
                    "DrawPath fill=0x00000000 stroke=0xff112233 rule=winding stroke_state=[{gs}] matrix=none ",
                    "points=[move(1.0000,2.0000) line(3.0000,4.0000)]\n",
                    "  knockout=false flags= dash=[]\n"
                ),
                gs = GS_DEFAULT
            )
        );
    }

    #[test]
    fn draw_path_two_points_with_a_stroke_is_drawn_as_a_path() {
        let (mut device, log) = mock_device(MockConfig::default());
        let path = line_path(&[(1.0, 2.0), (3.0, 4.0)]);
        let mut graph_state = GraphStateData::default();
        graph_state.set_line_width(2.5);
        assert!(device.draw_path(
            &path,
            Some(&M),
            Some(&graph_state),
            0,
            0xff00_00ff,
            &FillRenderOptions::default()
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0xff0000ff rule=no-fill ",
                    "stroke_state=[width=2.5000 cap=butt join=miter miter=10.0000] matrix={m} ",
                    "points=[move(1.0000,2.0000) line(3.0000,4.0000)]\n",
                    "  knockout=false flags= dash=[]\n"
                ),
                m = M_STR
            )
        );
    }

    #[test]
    fn draw_path_rect_is_filled_as_a_rect() {
        let (mut device, log) = mock_device(MockConfig::default());

        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "FillRect [2,4,14,12] color=0xff00ff00\n");

        // Through a matrix.
        let mut path = Path::new();
        path.append_rect(1.0, 2.0, 3.0, 4.0);
        assert!(device.draw_path(
            &path,
            Some(&M),
            None,
            0x8000_ff00,
            0,
            &FillRenderOptions::even_odd_options()
        ));
        assert_eq!(take(&log), "FillRect [12,24,16,28] color=0x8000ff00\n");

        // The outer rectangle [2,4,5,7] is one more than the rounded-up
        // width 2 and height 2, so one side moves in each way (left 0.75 >
        // right 0.5: the left does; 6.5 - 4 = 2.5 > 7 - 4.75 = 2.25: the
        // top does).
        let mut path = Path::new();
        path.append_rect(2.75, 4.75, 4.5, 6.5);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "FillRect [3,5,5,7] color=0xff00ff00\n");

        // Equal overhangs: the right and the bottom are cut.
        let mut path = Path::new();
        path.append_rect(2.75, 4.75, 4.25, 6.25);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "FillRect [2,4,4,6] color=0xff00ff00\n");

        // A rectangle that the matrix makes zero wide is one pixel wide.
        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);
        let flatten = Matrix::new(0.0, 0.0, 0.0, 1.0, 5.0, 0.0);
        assert!(device.draw_path(
            &path,
            Some(&flatten),
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "FillRect [5,4,6,12] color=0xff00ff00\n");

        // A graph state without a visible stroke colour does not change it.
        let graph_state = GraphStateData::default();
        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff00_ff00,
            0x00ff_ffff,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "FillRect [2,4,14,12] color=0xff00ff00\n");
    }

    #[test]
    fn draw_path_rect_too_large_fails() {
        let (mut device, log) = mock_device(MockConfig::default());
        let mut path = Path::new();
        path.append_rect(-3e9, 0.0, 3e9, 10.0);
        assert!(!device.draw_path(
            &path,
            None,
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(take(&log), "");
    }

    #[test]
    fn draw_path_rect_not_as_a_rect() {
        const RECT_POINTS: &str = concat!(
            "points=[move(2.0000,4.0000) line(2.0000,12.0000) line(14.0000,12.0000) ",
            "line(14.0000,4.0000) line(2.0000,4.0000,close)]\n"
        );
        let mut path = Path::new();
        path.append_rect(2.0, 4.0, 14.0, 12.0);

        // With anti-aliased rectangles asked for, the driver gets the path.
        let (mut device, log) = mock_device(MockConfig::default());
        let options = FillRenderOptions {
            rect_aa: true,
            ..FillRenderOptions::winding_options()
        };
        assert!(device.draw_path(&path, None, None, 0xff00_ff00, 0, &options));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff00ff00 stroke=0x00000000 rule=winding stroke_state=[none] matrix=none {RECT_POINTS}  knockout=false flags=rect_aa\n"
            )
        );

        // With a stroke as well.
        let graph_state = GraphStateData::default();
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff00_ff00,
            0xff00_0000,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff00ff00 stroke=0xff000000 rule=winding stroke_state=[{GS_DEFAULT}] matrix=none {RECT_POINTS}  knockout=false flags= dash=[]\n"
            )
        );

        // And when the driver cannot fill rectangles.
        let (mut device, log) = mock_device(MockConfig {
            fill_rect: false,
            ..MockConfig::default()
        });
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff00_ff00,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                "FillRect [2,4,14,12] color=0xff00ff00\nDrawPath fill=0xff00ff00 stroke=0x00000000 rule=winding stroke_state=[none] matrix=none {RECT_POINTS}  knockout=false flags=\n"
            )
        );
        assert!(!device.fill_rect(&Rect::new(1, 2, 3, 4), 0xff00_ff00));
    }

    #[test]
    fn draw_path_line_there_and_back() {
        const POINTS: &str =
            "points=[move(1.0000,1.0000) line(5.0000,1.0000) line(1.0000,1.0000)]\n";
        let path = line_path(&[(1.0, 1.0), (5.0, 1.0), (1.0, 1.0)]);

        // A hairline at a quarter of the alpha, then the path itself.
        let (mut device, log) = mock_device(MockConfig::default());
        assert!(device.draw_path(
            &path,
            Some(&M),
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0x3f112233 rule=no-fill stroke_state=[{gs}] matrix={m} ",
                    "points=[move(1.0000,1.0000) line(5.0000,1.0000)]\n",
                    "  knockout=false flags=zero_area dash=[]\n",
                    "DrawPath fill=0xff112233 stroke=0x00000000 rule=winding stroke_state=[none] matrix={m} {points}",
                    "  knockout=false flags=\n"
                ),
                gs = GS_ZERO,
                m = M_STR,
                points = POINTS
            )
        );

        // The identity is not passed on with the hairline.
        let identity = Matrix::IDENTITY;
        device.set_group_knockout(true);
        let options = FillRenderOptions {
            aliased_path: true,
            ..FillRenderOptions::even_odd_options()
        };
        assert!(device.draw_path(&path, Some(&identity), None, 0x8011_2233, 0, &options));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0x20112233 rule=no-fill stroke_state=[{gs}] matrix=none ",
                    "points=[move(1.0000,1.0000) line(5.0000,1.0000)]\n",
                    "  knockout=true flags=aliased_path,zero_area dash=[]\n",
                    "DrawPath fill=0x80112233 stroke=0x00000000 rule=even-odd stroke_state=[none] ",
                    "matrix=[1.0000,0.0000,0.0000,1.0000,0.0000,0.0000] {points}",
                    "  knockout=true flags=aliased_path\n"
                ),
                gs = GS_ZERO,
                points = POINTS
            )
        );
    }

    #[test]
    fn draw_path_line_there_and_back_adjusted() {
        // A driver with a type (AGG has 1) gets the hairline in device
        // space, on pixel centres.
        let (mut device, log) = mock_device(MockConfig {
            driver_type: 1,
            ..MockConfig::default()
        });
        let path = line_path(&[(1.25, 1.0), (5.0, 1.0), (1.25, 1.0)]);
        assert!(device.draw_path(
            &path,
            Some(&M),
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        // (1.25, 1) -> (12.5, 22) -> (12.5, 22.5); (5, 1) -> (20, 22) ->
        // (20.5, 22.5).
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0x3f112233 rule=no-fill stroke_state=[{gs}] matrix=none ",
                    "points=[move(12.5000,22.5000) line(20.5000,22.5000)]\n",
                    "  knockout=false flags=zero_area dash=[]\n",
                    "DrawPath fill=0xff112233 stroke=0x00000000 rule=winding stroke_state=[none] matrix={m} ",
                    "points=[move(1.2500,1.0000) line(5.0000,1.0000) line(1.2500,1.0000)]\n",
                    "  knockout=false flags=\n"
                ),
                gs = GS_ZERO,
                m = M_STR
            )
        );

        // Without a matrix the points are still moved to pixel centres.
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert!(take(&log).starts_with(&format!(
            concat!(
                "DrawPath fill=0x00000000 stroke=0x3f112233 rule=no-fill stroke_state=[{gs}] matrix=none ",
                "points=[move(1.5000,1.5000) line(5.5000,1.5000)]\n"
            ),
            gs = GS_ZERO
        )));
    }

    #[test]
    fn draw_path_three_equal_points() {
        // No area and no line: an empty hairline path in the full colour.
        let (mut device, log) = mock_device(MockConfig::default());
        let path = line_path(&[(1.0, 1.0), (1.0, 1.0), (1.0, 1.0)]);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0xff112233 rule=no-fill stroke_state=[{gs}] matrix=none ",
                    "points=[]\n",
                    "  knockout=false flags=zero_area dash=[]\n",
                    "DrawPath fill=0xff112233 stroke=0x00000000 rule=winding stroke_state=[none] matrix=none ",
                    "points=[move(1.0000,1.0000) line(1.0000,1.0000) line(1.0000,1.0000)]\n",
                    "  knockout=false flags=\n"
                ),
                gs = GS_ZERO
            )
        );
    }

    #[test]
    fn draw_path_palindromic_sub_path() {
        let (mut device, log) = mock_device(MockConfig::default());
        let path = line_path(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 0.0)]);
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0x3f112233 rule=no-fill stroke_state=[{gs}] matrix=none ",
                    "points=[move(4.0000,4.0000) line(4.0000,0.0000) move(4.0000,0.0000) line(0.0000,0.0000)]\n",
                    "  knockout=false flags=zero_area dash=[]\n",
                    "DrawPath fill=0xff112233 stroke=0x00000000 rule=winding stroke_state=[none] matrix=none ",
                    "points=[move(0.0000,0.0000) line(4.0000,0.0000) line(4.0000,4.0000) line(4.0000,0.0000) ",
                    "line(0.0000,0.0000)]\n",
                    "  knockout=false flags=\n"
                ),
                gs = GS_ZERO
            )
        );
    }

    /// The hairline path that `draw_path` sends for a filled `path` before
    /// the path itself, as the display list prints its points; `None` if
    /// only the path is sent.
    fn zero_area_points(path: &Path) -> Option<String> {
        let (mut device, log) = mock_device(MockConfig::default());
        assert!(device.draw_path(
            path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::winding_options()
        ));
        let text = take(&log);
        let lines: Vec<&str> = text.lines().collect();
        match lines.len() {
            2 => None,
            4 => {
                let prefix = format!(
                    "DrawPath fill=0x00000000 stroke=0x3f112233 rule=no-fill stroke_state=[{GS_ZERO}] matrix=none points="
                );
                assert!(lines[0].starts_with(&prefix), "{}", lines[0]);
                assert_eq!(lines[1], "  knockout=false flags=zero_area dash=[]");
                Some(lines[0][prefix.len()..].to_string())
            }
            _ => panic!("unexpected calls:\n{text}"),
        }
    }

    #[test]
    fn draw_path_folding_lines() {
        // Horizontal: out to 10 and back to 5; the shorter part is drawn.
        let path = line_path(&[(0.0, 0.0), (10.0, 0.0), (5.0, 0.0), (5.0, 5.0)]);
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(10.0000,0.0000) line(5.0000,0.0000)]")
        );

        // Vertical, the part after the turn being the shorter one.
        let path = line_path(&[(0.0, 0.0), (0.0, 10.0), (0.0, 4.0), (3.0, 4.0)]);
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(0.0000,10.0000) line(0.0000,4.0000)]")
        );

        // Vertical, the part before the turn being the shorter one.
        let path = line_path(&[(0.0, 7.0), (0.0, 10.0), (0.0, 0.0), (3.0, 0.0)]);
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(0.0000,7.0000) line(0.0000,10.0000)]")
        );

        // Diagonal.
        let path = line_path(&[(0.0, 0.0), (4.0, 4.0), (2.0, 2.0), (2.0, 5.0)]);
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(4.0000,4.0000) line(2.0000,2.0000)]")
        );

        // A line that goes on in the same direction does not fold.
        let path = line_path(&[(0.0, 0.0), (4.0, 0.0), (9.0, 0.0), (9.0, 5.0)]);
        assert_eq!(zero_area_points(&path), None);

        // Neither does a triangle.
        let path = line_path(&[(0.0, 0.0), (10.0, 0.0), (5.0, 8.0)]);
        assert_eq!(zero_area_points(&path), None);

        // Each sub path is looked at on its own: a triangle, then a line
        // there and back.
        let mut path = line_path(&[(0.0, 0.0), (10.0, 0.0), (5.0, 8.0)]);
        path.append(&line_path(&[(1.0, 1.0), (5.0, 1.0), (1.0, 1.0)]), None);
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(1.0000,1.0000) line(5.0000,1.0000)]")
        );
    }

    #[test]
    fn draw_path_curves_and_malformed_paths() {
        // A curve is passed over.
        let mut path = Path::new();
        path.append_point(PointF::new(0.0, 0.0), PathPointType::Move);
        path.append_point(PointF::new(1.0, 1.0), PathPointType::Bezier);
        path.append_point(PointF::new(2.0, 2.0), PathPointType::Bezier);
        path.append_point(PointF::new(3.0, 3.0), PathPointType::Bezier);
        assert_eq!(zero_area_points(&path), None);

        // So is half a curve at the end (the original reads past the end).
        let mut path = line_path(&[(0.0, 0.0), (5.0, 5.0)]);
        path.append_point(PointF::new(1.0, 1.0), PathPointType::Bezier);
        assert_eq!(zero_area_points(&path), None);
        let mut path = line_path(&[(0.0, 0.0), (5.0, 5.0), (9.0, 0.0)]);
        path.append_point(PointF::new(1.0, 1.0), PathPointType::Bezier);
        path.append_point(PointF::new(2.0, 1.0), PathPointType::Bezier);
        assert_eq!(zero_area_points(&path), None);

        // A path that does not start with a move: its first line has no
        // point before it (the original reads before the start); the fold
        // after it is found.
        let mut path = Path::new();
        for (x, y) in [(0.0, 0.0), (4.0, 0.0), (2.0, 0.0), (2.0, 3.0)] {
            path.append_point(PointF::new(x, y), PathPointType::Line);
        }
        assert_eq!(
            zero_area_points(&path).as_deref(),
            Some("[move(4.0000,0.0000) line(2.0000,0.0000)]")
        );

        // An empty path and a single point.
        assert_eq!(zero_area_points(&Path::new()), None);
        assert_eq!(zero_area_points(&line_path(&[(1.0, 1.0)])), None);
    }

    #[test]
    fn draw_path_no_hairlines_for_strokes_and_text() {
        let path = line_path(&[(1.0, 1.0), (5.0, 1.0), (1.0, 1.0)]);
        let main =
            "matrix=none points=[move(1.0000,1.0000) line(5.0000,1.0000) line(1.0000,1.0000)]\n";

        let (mut device, log) = mock_device(MockConfig::default());
        let options = FillRenderOptions {
            text_mode: true,
            ..FillRenderOptions::winding_options()
        };
        assert!(device.draw_path(&path, None, None, 0xff11_2233, 0, &options));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff112233 stroke=0x00000000 rule=winding stroke_state=[none] {main}  knockout=false flags=text_mode\n"
            )
        );

        // No fill.
        assert!(device.draw_path(
            &path,
            None,
            None,
            0xff11_2233,
            0,
            &FillRenderOptions::default()
        ));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff112233 stroke=0x00000000 rule=no-fill stroke_state=[none] {main}  knockout=false flags=\n"
            )
        );

        // A visible stroke.
        let graph_state = GraphStateData::default();
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff11_2233,
            0x0100_0000,
            &FillRenderOptions::winding_options()
        ));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff112233 stroke=0x01000000 rule=winding stroke_state=[{GS_DEFAULT}] {main}  knockout=false flags= dash=[]\n"
            )
        );

        // Fill and opaque stroke with the stroke option: straight to the
        // driver.
        let options = FillRenderOptions {
            stroke: true,
            ..FillRenderOptions::winding_options()
        };
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff11_2233,
            0xff00_0000,
            &options
        ));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0xff112233 stroke=0xff000000 rule=winding stroke_state=[{GS_DEFAULT}] {main}  knockout=false flags=stroke dash=[]\n"
            )
        );

        // The same with a fill that cannot be seen.
        assert!(device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0x0011_2233,
            0x8000_0000,
            &options
        ));
        assert_eq!(
            take(&log),
            format!(
                "DrawPath fill=0x00112233 stroke=0x80000000 rule=winding stroke_state=[{GS_DEFAULT}] {main}  knockout=false flags=stroke dash=[]\n"
            )
        );
    }

    #[test]
    fn draw_path_fill_and_stroke_needs_get_bits() {
        let mut path = Path::new();
        path.append_rect(2.0, 2.0, 6.0, 6.0);
        let mut graph_state = GraphStateData::default();
        graph_state.set_line_width(2.0);
        let options = FillRenderOptions {
            stroke: true,
            ..FillRenderOptions::winding_options()
        };

        // A device that cannot read its pixels cannot do it.
        let (mut device, log) = mock_device(MockConfig::default());
        assert!(!device.draw_path(
            &path,
            None,
            Some(&graph_state),
            0xff11_2233,
            0x8044_5566,
            &options
        ));
        assert_eq!(take(&log), "");

        // Neither can it be done for a box that does not fit in integers.
        let (mut device, log) = mock_device(MockConfig {
            get_bits: true,
            ..MockConfig::default()
        });
        let mut huge = Path::new();
        huge.append_rect(-3e9, 0.0, 3e9, 10.0);
        assert!(!device.draw_path(
            &huge,
            None,
            Some(&graph_state),
            0xff11_2233,
            0x8044_5566,
            &options
        ));
        assert_eq!(take(&log), "");
    }

    // Needs the AGG driver: the group is drawn with a device made by
    // `create_for_bitmap`.
    #[test]
    fn draw_path_fill_and_stroke_goes_through_a_bitmap() {
        let mut path = Path::new();
        path.append_rect(2.0, 2.0, 6.0, 6.0);
        let mut graph_state = GraphStateData::default();
        graph_state.set_line_width(2.0);
        let options = FillRenderOptions {
            stroke: true,
            ..FillRenderOptions::winding_options()
        };
        let rect = M
            .transform_rect(&path.get_bounding_box_for_stroke_path(2.0, 10.0))
            .get_outer_rect();
        let (l, t, w, h) = (rect.left, rect.top, rect.width(), rect.height());
        assert!(w > 0 && h > 0);

        // Without alpha in the output, the pixels under the box are read.
        let (mut device, log) = mock_device(MockConfig {
            get_bits: true,
            alpha_output: false,
            ..MockConfig::default()
        });
        assert!(device.draw_path(
            &path,
            Some(&M),
            Some(&graph_state),
            0xff11_2233,
            0x8044_5566,
            &options
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "GetDIBits size=[{w},{h}] bpp=24 at=({l},{t})\n",
                    "SetDIBits size=[{w},{h}] bpp=24 dest=({l},{t}) src=[0,0,{w},{h}] color=0x00000000\n",
                    "  blend=Normal\n"
                ),
                w = w,
                h = h,
                l = l,
                t = t
            )
        );

        // With alpha, the group starts empty.
        let (mut device, log) = mock_device(MockConfig {
            get_bits: true,
            ..MockConfig::default()
        });
        assert!(device.draw_path(
            &path,
            Some(&M),
            Some(&graph_state),
            0xff11_2233,
            0x8044_5566,
            &options
        ));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "SetDIBits size=[{w},{h}] bpp=32 dest=({l},{t}) src=[0,0,{w},{h}] color=0x00000000\n",
                    "  blend=Normal\n"
                ),
                w = w,
                h = h,
                l = l,
                t = t
            )
        );
    }

    #[test]
    fn get_dibits_needs_the_capability() {
        let mut bitmap = DIBitmap::with_size(2, 2, DibFormat::Bgra).unwrap();
        let (device, log) = mock_device(MockConfig::default());
        assert!(!device.get_dibits(&mut bitmap, 1, 2));
        assert_eq!(take(&log), "");
        assert!(device.get_back_drop().is_none());

        let (device, log) = mock_device(MockConfig {
            get_bits: true,
            ..MockConfig::default()
        });
        assert!(device.get_dibits(&mut bitmap, 1, 2));
        assert_eq!(take(&log), "GetDIBits size=[2,2] bpp=32 at=(1,2)\n");
    }

    #[test]
    fn set_dibits_clips_to_the_clip_box() {
        let (mut device, log) = mock_device(MockConfig::default());
        let bitmap = DIBitmap::with_size(4, 3, DibFormat::Bgra).unwrap();

        assert!(device.set_dibits(&bitmap, 5, 6));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=32 dest=(5,6) src=[0,0,4,3] color=0x00000000\n  blend=Normal\n"
        );

        // Over the right and bottom edges.
        assert!(device.set_dibits(&bitmap, 18, 28));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=32 dest=(18,28) src=[0,0,2,2] color=0x00000000\n  blend=Normal\n"
        );

        // Over the left and top edges.
        assert!(device.set_dibits(&bitmap, -1, -2));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=32 dest=(0,0) src=[1,2,4,3] color=0x00000000\n  blend=Normal\n"
        );

        // Outside: nothing to do, which is a success.
        assert!(device.set_dibits(&bitmap, 20, 0));
        assert!(device.set_dibits(&bitmap, 0, -3));
        assert_eq!(take(&log), "");

        // The clip box of the device is what counts.
        device.set_base_clip(&Rect::new(6, 7, 8, 8));
        device.update_clip_box();
        take(&log);
        assert!(device.set_dibits(&bitmap, 5, 6));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=32 dest=(6,7) src=[1,1,3,2] color=0x00000000\n  blend=Normal\n"
        );
    }

    #[test]
    fn set_dibits_with_blend_the_driver_cannot_do() {
        let bitmap = DIBitmap::with_size(4, 3, DibFormat::Bgra).unwrap();

        // A driver that blends gets the blend mode.
        let (mut device, log) = mock_device(MockConfig {
            blend_mode: true,
            ..MockConfig::default()
        });
        assert!(device.set_dibits_with_blend(&bitmap, 5, 6, BlendMode::Multiply));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=32 dest=(5,6) src=[0,0,4,3] color=0x00000000\n  blend=Multiply\n"
        );

        // One that neither blends nor gives its pixels fails.
        let (mut device, log) = mock_device(MockConfig::default());
        assert!(!device.set_dibits_with_blend(&bitmap, 5, 6, BlendMode::Multiply));
        assert_eq!(take(&log), "");

        // One that gives its pixels: they are read, blended with here and
        // put back.
        let (mut device, log) = mock_device(MockConfig {
            get_bits: true,
            ..MockConfig::default()
        });
        assert!(device.set_dibits_with_blend(&bitmap, 18, 28, BlendMode::Multiply));
        assert_eq!(
            take(&log),
            concat!(
                "GetDIBits size=[2,2] bpp=32 at=(18,28)\n",
                "SetDIBits size=[2,2] bpp=32 dest=(18,28) src=[0,0,2,2] color=0x00000000\n",
                "  blend=Normal\n"
            )
        );

        // The same for an image with alpha on a driver that takes none.
        let (mut device, log) = mock_device(MockConfig {
            get_bits: true,
            alpha_image: false,
            ..MockConfig::default()
        });
        assert!(device.set_dibits(&bitmap, -1, -2));
        assert_eq!(
            take(&log),
            concat!(
                "GetDIBits size=[3,1] bpp=32 at=(0,0)\n",
                "SetDIBits size=[3,1] bpp=32 dest=(0,0) src=[0,0,3,1] color=0x00000000\n",
                "  blend=Normal\n"
            )
        );

        // An image without alpha goes straight to it.
        let opaque = DIBitmap::with_size(4, 3, DibFormat::Bgr).unwrap();
        assert!(device.set_dibits(&opaque, 5, 6));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=24 dest=(5,6) src=[0,0,4,3] color=0x00000000\n  blend=Normal\n"
        );
    }

    #[test]
    fn stretch_dibits_and_masks() {
        let (mut device, log) = mock_device(MockConfig::default());
        let bitmap = DIBitmap::with_size(4, 3, DibFormat::Bgra).unwrap();
        let mask = DIBitmap::with_size(4, 3, DibFormat::Mask8bpp).unwrap();

        assert!(device.stretch_dibits(&bitmap, 15, 25, 10, 10));
        assert_eq!(
            take(&log),
            concat!(
                "StretchDIBits size=[4,3] bpp=32 dest=[15,25,10,10] color=0x00000000\n",
                "  clip=[15,25,20,30] blend=Normal options=false\n"
            )
        );

        let options = ResampleOptions {
            interpolate_bilinear: true,
            ..ResampleOptions::new()
        };
        assert!(device.stretch_dibits_with_flags_and_blend(
            &bitmap,
            -5,
            -5,
            10,
            10,
            &options,
            BlendMode::Screen
        ));
        assert_eq!(
            take(&log),
            concat!(
                "StretchDIBits size=[4,3] bpp=32 dest=[-5,-5,10,10] color=0x00000000\n",
                "  clip=[0,0,5,5] blend=Screen options=true\n"
            )
        );

        // Outside the clip box the driver is not asked.
        assert!(device.stretch_dibits(&bitmap, 100, 100, 5, 5));
        assert_eq!(take(&log), "");

        // A mask is always passed on, with an empty clip rectangle then.
        assert!(device.stretch_bit_mask(&mask, 100, 100, 5, 5, 0xff11_2233));
        assert_eq!(
            take(&log),
            concat!(
                "StretchDIBits size=[4,3] bpp=8 dest=[100,100,5,5] color=0xff112233\n",
                "  clip=[0,0,0,0] blend=Normal options=false\n"
            )
        );
        assert!(device.stretch_bit_mask_with_flags(&mask, 15, 25, 10, 10, 0x8011_2233, &options));
        assert_eq!(
            take(&log),
            concat!(
                "StretchDIBits size=[4,3] bpp=8 dest=[15,25,10,10] color=0x80112233\n",
                "  clip=[15,25,20,30] blend=Normal options=true\n"
            )
        );

        // SetBitMask does not clip.
        assert!(device.set_bit_mask(&mask, 18, -2, 0xff11_2233));
        assert_eq!(
            take(&log),
            "SetDIBits size=[4,3] bpp=8 dest=(18,-2) src=[0,0,4,3] color=0xff112233\n  blend=Normal\n"
        );
    }

    #[test]
    fn start_and_continue_dibits() {
        let (mut device, log) = mock_device(MockConfig {
            continuation: true,
            ..MockConfig::default()
        });
        let bitmap: DibSource = Rc::new(DIBitmap::with_size(4, 3, DibFormat::Bgra).unwrap());

        let mut result = device.start_dibits(
            Rc::clone(&bitmap),
            0.5,
            0xff11_2233,
            &M,
            &ResampleOptions::new(),
        );
        assert_eq!(result.result, DriverResult::Success);
        assert_eq!(
            take(&log),
            format!(
                "StartDIBits size=[4,3] bpp=32 matrix={M_STR} alpha=0.5000 color=0xff112233\n  blend=Normal\n"
            )
        );
        let continuation = result.continuation.as_deref_mut().unwrap();
        assert!(device.continue_dibits(continuation, None));
        assert_eq!(take(&log), "ContinueDIBits ours=true pause=false\n");

        let result = device.start_dibits_with_blend(
            bitmap,
            1.0,
            0,
            &M,
            &ResampleOptions::new(),
            BlendMode::Darken,
        );
        assert_eq!(result.result, DriverResult::Success);
        assert_eq!(
            take(&log),
            format!(
                "StartDIBits size=[4,3] bpp=32 matrix={M_STR} alpha=1.0000 color=0x00000000\n  blend=Darken\n"
            )
        );
    }

    #[test]
    fn draw_fill_rect_and_area() {
        let (mut device, log) = mock_device(MockConfig::default());
        let rect = FloatRect::new(1.0, 2.0, 3.0, 4.0);

        device.draw_fill_rect(Some(&M), &rect, 0xff00_00ff);
        assert_eq!(take(&log), "FillRect [12,24,16,28] color=0xff0000ff\n");

        device.draw_fill_rect_with_color(None, &rect, &Color::make_rgb(0.0, 1.0, 0.0), 128);
        assert_eq!(take(&log), "FillRect [1,2,3,4] color=0x8000ff00\n");

        device.draw_fill_area(
            &M,
            &[
                PointF::new(0.0, 0.0),
                PointF::new(10.0, 0.0),
                PointF::new(5.0, 8.0),
            ],
            0xff00_00ff,
        );
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0xff0000ff stroke=0x00000000 rule=even-odd stroke_state=[none] matrix={m} ",
                    "points=[move(0.0000,0.0000) line(10.0000,0.0000) line(5.0000,8.0000)]\n",
                    "  knockout=false flags=\n"
                ),
                m = M_STR
            )
        );

        device.draw_fill_area(&M, &[], 0xff00_00ff);
        assert_eq!(take(&log), "");
    }

    #[test]
    fn draw_stroke_rect_and_line() {
        let (mut device, log) = mock_device(MockConfig::default());
        let rect = FloatRect::new(1.0, 2.0, 3.0, 4.0);

        device.draw_stroke_rect(&M, &rect, 0xff00_00ff, 2.5);
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0xff0000ff rule=even-odd ",
                    "stroke_state=[width=2.5000 cap=butt join=miter miter=10.0000] matrix={m} ",
                    "points=[move(1.0000,2.0000) line(1.0000,4.0000) line(3.0000,4.0000) line(3.0000,2.0000) ",
                    "line(1.0000,2.0000,close)]\n",
                    "  knockout=false flags= dash=[]\n"
                ),
                m = M_STR
            )
        );

        device.draw_stroke_line(
            None,
            PointF::new(1.0, 2.0),
            PointF::new(3.0, 4.0),
            0xff00_00ff,
            1.5,
        );
        assert_eq!(
            take(&log),
            concat!(
                "DrawPath fill=0x00000000 stroke=0xff0000ff rule=even-odd ",
                "stroke_state=[width=1.5000 cap=butt join=miter miter=10.0000] matrix=none ",
                "points=[move(1.0000,2.0000) line(3.0000,4.0000)]\n",
                "  knockout=false flags= dash=[]\n"
            )
        );
    }

    #[test]
    fn draw_shadow() {
        let (mut device, log) = mock_device(MockConfig::default());
        device.draw_shadow(&M, &FloatRect::new(0.0, 0.0, 10.0, 3.0), 0x80, 100, 160);
        let line = |color: &str, y: &str| {
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke={color} rule=even-odd ",
                    "stroke_state=[width=1.5000 cap=butt join=miter miter=10.0000] matrix={m} ",
                    "points=[move(0.0000,{y}) line(10.0000,{y})]\n",
                    "  knockout=false flags= dash=[]\n"
                ),
                color = color,
                m = M_STR,
                y = y
            )
        };
        // The gray goes up by 60 / 3 a unit: 110, 130, 150.
        assert_eq!(
            take(&log),
            [
                line("0x806e6e6e", "0.5000"),
                line("0x80828282", "1.5000"),
                line("0x80969696", "2.5000")
            ]
            .concat()
        );

        // Too low for one line.
        device.draw_shadow(&M, &FloatRect::new(0.0, 0.0, 10.0, 0.5), 0x80, 100, 160);
        assert_eq!(take(&log), "");

        // Where a step of one is lost in the size of the numbers, one line
        // is drawn (the original does not come back).
        device.draw_shadow(&M, &FloatRect::new(0.0, 1e10, 10.0, 1e12), 0x80, 100, 160);
        assert_eq!(take(&log).lines().count(), 2);
        device.draw_shadow(
            &M,
            &FloatRect::new(0.0, f32::NEG_INFINITY, 10.0, f32::INFINITY),
            0x80,
            100,
            160,
        );
        assert_eq!(take(&log).lines().count(), 2);
    }

    #[test]
    fn draw_border() {
        let (mut device, log) = mock_device(MockConfig::default());
        let rect = FloatRect::new(10.0, 20.0, 110.0, 70.0);
        let red = Color::make_rgb(1.0, 0.0, 0.0);
        let green = Color::make_rgb(0.0, 1.0, 0.0);
        let blue = Color::make_rgb(0.0, 0.0, 1.0);
        const OUTER: &str = concat!(
            "move(10.0000,20.0000) line(10.0000,70.0000) line(110.0000,70.0000) line(110.0000,20.0000) ",
            "line(10.0000,20.0000,close)"
        );

        device.draw_border(
            None,
            &rect,
            0.0,
            &red,
            &green,
            &blue,
            BorderStyle::Solid,
            255,
        );
        device.draw_border(
            None,
            &rect,
            -1.0,
            &red,
            &green,
            &blue,
            BorderStyle::Dash,
            255,
        );
        assert_eq!(take(&log), "");

        device.draw_border(
            Some(&M),
            &rect,
            2.0,
            &red,
            &green,
            &blue,
            BorderStyle::Solid,
            255,
        );
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0xffff0000 stroke=0x00000000 rule=even-odd stroke_state=[none] matrix={m} ",
                    "points=[{outer} move(12.0000,22.0000) line(12.0000,68.0000) line(108.0000,68.0000) ",
                    "line(108.0000,22.0000) line(12.0000,22.0000,close)]\n",
                    "  knockout=false flags=\n"
                ),
                m = M_STR,
                outer = OUTER
            )
        );

        device.draw_border(
            None,
            &rect,
            2.0,
            &red,
            &green,
            &blue,
            BorderStyle::Dash,
            255,
        );
        assert_eq!(
            take(&log),
            concat!(
                "DrawPath fill=0x00000000 stroke=0xffff0000 rule=winding ",
                "stroke_state=[width=2.0000 cap=butt join=miter miter=10.0000] matrix=none ",
                "points=[move(11.0000,21.0000) line(11.0000,69.0000) line(109.0000,69.0000) ",
                "line(109.0000,21.0000) line(11.0000,21.0000)]\n",
                "  knockout=false flags= dash=[3.0, 3.0]\n"
            )
        );

        for style in [BorderStyle::Beveled, BorderStyle::Inset] {
            device.draw_border(None, &rect, 2.0, &red, &green, &blue, style, 128);
            assert_eq!(
                take(&log),
                format!(
                    concat!(
                        "DrawPath fill=0x8000ff00 stroke=0x00000000 rule=even-odd stroke_state=[{gs}] matrix=none ",
                        "points=[move(11.0000,21.0000) line(11.0000,69.0000) line(109.0000,69.0000) ",
                        "line(108.0000,68.0000) line(12.0000,68.0000) line(12.0000,22.0000) ",
                        "line(11.0000,21.0000)]\n",
                        "  knockout=false flags= dash=[]\n",
                        "DrawPath fill=0x800000ff stroke=0x00000000 rule=even-odd stroke_state=[{gs}] matrix=none ",
                        "points=[move(109.0000,69.0000) line(109.0000,21.0000) line(11.0000,21.0000) ",
                        "line(12.0000,22.0000) line(108.0000,22.0000) line(108.0000,68.0000) ",
                        "line(109.0000,69.0000)]\n",
                        "  knockout=false flags= dash=[]\n",
                        "DrawPath fill=0x80ff0000 stroke=0x00000000 rule=even-odd stroke_state=[{gs}] matrix=none ",
                        "points=[{outer} move(11.0000,21.0000) line(11.0000,69.0000) line(109.0000,69.0000) ",
                        "line(109.0000,21.0000) line(11.0000,21.0000,close)]\n",
                        "  knockout=false flags= dash=[]\n"
                    ),
                    gs = GS_DEFAULT,
                    outer = OUTER
                )
            );
        }

        device.draw_border(
            None,
            &rect,
            2.0,
            &red,
            &green,
            &blue,
            BorderStyle::Underline,
            255,
        );
        assert_eq!(
            take(&log),
            concat!(
                "DrawPath fill=0x00000000 stroke=0xffff0000 rule=even-odd ",
                "stroke_state=[width=2.0000 cap=butt join=miter miter=10.0000] matrix=none ",
                "points=[move(10.0000,21.0000) line(110.0000,21.0000)]\n",
                "  knockout=false flags= dash=[]\n"
            )
        );
    }

    #[test]
    fn draw_focus_rect() {
        let (mut device, log) = mock_device(MockConfig::default());
        crate::device::draw_focus_rect(&mut device, &M, &FloatRect::new(1.0, 2.0, 3.0, 4.0));
        assert_eq!(
            take(&log),
            format!(
                concat!(
                    "DrawPath fill=0x00000000 stroke=0xff000000 rule=even-odd stroke_state=[{gs}] matrix={m} ",
                    "points=[move(1.0000,4.0000) line(1.0000,2.0000) line(3.0000,2.0000) line(3.0000,4.0000) ",
                    "line(1.0000,4.0000)]\n",
                    "  knockout=false flags= dash=[1.0]\n"
                ),
                gs = GS_DEFAULT,
                m = M_STR
            )
        );
    }
}
