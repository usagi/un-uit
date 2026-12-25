//! Five-scale (`1.0 / 1.25 / 1.5 / 1.75 / 2.0`) partial-repaint byte-identity
//! regression tests for composite `unuit-ui` components.
#![cfg(all(feature = "expressive", feature = "data", feature = "workspace"))]

use unuit::{Bounds, area};
#[cfg(feature = "system-fonts")]
use unuit_ui::{
	Column, Form, Input, PanelStyle, Record, Split, Width,
	dialog::DialogHost,
	workspace::{TabStyle, Workspace},
};
use unuit_ui::{
	software::{Canvas, Fonts},
	standard::Surface,
	tab_sheet::{TabSheetColors, TabSheetLayout, TabSheetSpec, TabState, paint_dirty_dot, paint_frame},
};

const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];

#[cfg(feature = "system-fonts")]
fn assert_partial_matches_full(width: f32, height: f32, bg: u32, clips: &[Bounds], mut draw: impl FnMut(&mut Canvas<'_>)) {
	let mut fonts = Fonts::system().expect("system fonts required for repaint tests");
	for scale in SCALES {
		let w = (width * scale).ceil() as usize;
		let h = (height * scale).ceil() as usize;
		let mut full = vec![bg; w * h];
		{
			let mut c = Canvas::new(&mut full, w, scale, &mut fonts).unwrap();
			draw(&mut c);
		}
		for &clip in clips {
			let mut partial = vec![bg; w * h];
			{
				let mut c = Canvas::new(&mut partial, w, scale, &mut fonts).unwrap();
				c.clipped(clip, |c| draw(c)).unwrap();
			}
			let l = ((clip.x * scale).round() as usize).min(w);
			let t = ((clip.y * scale).round() as usize).min(h);
			let r = ((clip.right() * scale).round() as usize).min(w);
			let bt = ((clip.bottom() * scale).round() as usize).min(h);
			for y in 0..h {
				for x in 0..w {
					let expected = if x >= l && x < r && y >= t && y < bt { full[y * w + x] } else { bg };
					assert_eq!(partial[y * w + x], expected, "scale {scale} clip {clip:?} mismatch at ({x},{y})");
				}
			}
		}
	}
}

#[cfg(feature = "system-fonts")]
#[test]
fn split_form_partial_repaint_five_scales() {
	let mut form = Form::declare([Input::new(1u32, "Name"), Input::new(2, "Path"), Input::new(3, "Detail")]).unwrap();
	form.split(Split::new(2, [120., 120.], Width::Ratio(0.45)).unwrap()).unwrap();
	let bounds = area(8., 8., 460., 220.);
	let clips = [area(0., 0., 220., 120.), area(180.5, 40.3, 180.4, 110.2)];
	assert_partial_matches_full(480., 240., 0x10141c, &clips, |c| {
		form.paint_all(bounds, PanelStyle::default(), c, |_| {}).unwrap();
	});
}

#[cfg(feature = "system-fonts")]
#[test]
fn table_min_width_partial_repaint_five_scales() {
	let mut form = Form::build([unuit_ui::Control::table(
		1u32,
		[Column::new("ID", 96.).min_width(64.), Column::new("Label", 160.)],
		[Record::new(100, ["A-01", "Alpha"]), Record::new(101, ["B-02", "Beta"])],
		Some(100),
		3,
	)
	.unwrap()])
	.unwrap();
	let bounds = area(8., 8., 320., 200.);
	let clips = [area(0., 0., 160., 100.), area(70.5, 24.5, 190.2, 110.3)];
	assert_partial_matches_full(340., 220., 0x10141c, &clips, |c| {
		form.paint_all(bounds, PanelStyle::default(), c, |_| {}).unwrap();
	});
}

#[test]
fn tab_sheet_and_dirty_dot_partial_repaint_five_scales() {
	let colors = TabSheetColors {
		sheet_bg: 0x222a38,
		sheet_edge: 0x5c7c98,
		inactive_bg: 0x181f2b,
		inactive_hover_bg: 0x263042,
		inactive_pressed_bg: 0x303c52,
		inactive_edge: 0x424c5c,
		inactive_hover_edge: 0x587088,
		accent: Some(0x6fe4cc),
	};
	let bounds = area(8., 8., 300., 140.);
	let clips = [area(0., 0., 150., 60.), area(95.3, 12.7, 160.4, 70.6)];
	let mut fonts = Fonts::empty();
	for scale in SCALES {
		let w = (320. * scale).ceil() as usize;
		let h = (160. * scale).ceil() as usize;
		let layout = TabSheetLayout::compute_snapped(bounds, 3, Some(1), TabSheetSpec::default(), scale).unwrap();
		let mut full = vec![0x10141c; w * h];
		{
			let mut c = Canvas::new(&mut full, w, scale, &mut fonts).unwrap();
			paint_frame(&mut c, &layout, &[TabState::Hover, TabState::Ready, TabState::Pressed], &colors);
			paint_dirty_dot(&mut c, &layout.ears()[0], 0xffc857);
		}
		for clip in clips {
			let mut partial = vec![0x10141c; w * h];
			{
				let mut c = Canvas::new(&mut partial, w, scale, &mut fonts).unwrap();
				c.clipped(clip, |c| {
					paint_frame(c, &layout, &[TabState::Hover, TabState::Ready, TabState::Pressed], &colors);
					paint_dirty_dot(c, &layout.ears()[0], 0xffc857);
				})
				.unwrap();
			}
			let l = ((clip.x * scale).round() as usize).min(w);
			let t = ((clip.y * scale).round() as usize).min(h);
			let r = ((clip.right() * scale).round() as usize).min(w);
			let bt = ((clip.bottom() * scale).round() as usize).min(h);
			for y in 0..h {
				for x in 0..w {
					let expected = if x >= l && x < r && y >= t && y < bt {
						full[y * w + x]
					} else {
						0x10141c
					};
					assert_eq!(partial[y * w + x], expected, "scale {scale} mismatch at ({x},{y})");
				}
			}
		}
	}
}

#[cfg(feature = "system-fonts")]
#[test]
fn workspace_flat_and_folder_partial_repaint_and_state() {
	let bounds = area(8., 8., 360., 180.);
	let clips = [area(0., 0., 190., 70.), area(120.5, 18.2, 180.3, 120.4)];
	for style in [TabStyle::Flat, TabStyle::Folder] {
		let mut root = Form::declare([Input::new(10u32, "Host")]).unwrap();
		let second = Form::declare([Input::new(20u32, "User")]).unwrap();
		let third = Form::declare([Input::new(30u32, "Log")]).unwrap();
		let mut ws = Workspace::new(1u32, "Main").with_tab_style(style);
		assert_eq!(ws.tab_style(), style);
		ws.add_tab(2, "Auth", second).unwrap();
		ws.add_tab(3, "Audit", third).unwrap();
		assert!(ws.set_tab_dirty(1, true));
		assert!(ws.is_tab_dirty(1));
		assert!(ws.set_tab_disabled(2, Some("Locked")));
		assert_eq!(ws.tab_disabled_reason(2), Some("Locked"));

		let mut host = DialogHost::default();
		host.install(ws);
		assert!(!host.select_tab(&mut root, 2), "disabled tab must reject switch");
		assert!(host.select_tab(&mut root, 3), "enabled tab must switch");
		assert_partial_matches_full(380., 200., 0x10141c, &clips, |c| {
			host.paint(&mut root, bounds, c).unwrap();
		});
		if style == TabStyle::Folder {
			let tab1 = host.workspace().unwrap().tab_bounds(1).unwrap();
			let tab3 = host.workspace().unwrap().tab_bounds(3).unwrap();
			assert!(tab1.right() <= tab3.x + 1e-3 || tab3.right() <= tab1.x + 1e-3);
		}
	}
}

#[cfg(feature = "system-fonts")]
#[test]
fn workspace_folder_custom_spec_five_scale_partial_repaint() {
	let spec = TabSheetSpec {
		tab_height: 41.3,
		ear_recess: 5.0,
		ear_inset: 3.0,
		ear_radius: 7.0,
		active_ear_radius: 10.0,
		sheet_top_radius: 6.0,
		sheet_bottom_radius: 9.0,
		border_width: 1.0,
		accent_height: 3.0,
		accent_inset: 10.0,
		min_tab_width: 44.0,
	};
	let bounds = area(6.3, 5.7, 355.5, 185.0);
	let clips = [area(0.0, 0.0, 188.2, 62.5), area(110.4, 20.1, 195.7, 130.8)];
	let mut root = Form::declare([Input::new(10u32, "Host")]).unwrap();
	let second = Form::declare([Input::new(20u32, "User")]).unwrap();
	let third = Form::declare([Input::new(30u32, "Log")]).unwrap();
	let mut ws = Workspace::new(1u32, "Main")
		.with_tab_style(TabStyle::Folder)
		.with_tab_sheet_spec(spec);
	ws.add_tab(2, "Auth", second).unwrap();
	ws.add_tab(3, "Audit", third).unwrap();
	ws.set_tab_dirty(1, true);
	ws.set_tab_disabled(2, Some("Locked"));

	let mut host = DialogHost::default();
	host.install(ws);
	assert_partial_matches_full(380.0, 210.0, 0x10141c, &clips, |c| {
		host.paint(&mut root, bounds, c).unwrap();
	});
}
