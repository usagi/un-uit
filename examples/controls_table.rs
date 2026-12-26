//! Print the standard as JavaScript constants, for a page that follows it too.
use unuit::controls::*;
fn name(input: Input) -> String {
	let mut s = String::new();
	for (held, m) in [(input.main, "main+"), (input.shift, "shift+"), (input.alt, "alt+")] {
		if held {
			s += m;
		}
	}
	s + &match input.on {
		On::Key(Key::Char(c)) => c.to_string(),
		On::Key(Key::Escape) => "escape".into(),
		On::Key(Key::F(n)) => format!("f{n}"),
		On::Drag(b) => format!("drag:{b:?}").to_lowercase(),
		On::Double(b) => format!("double:{b:?}").to_lowercase(),
		On::Wheel => "wheel".into(),
		_ => unreachable!("{input}"),
	}
}
fn main() {
	for (variable, table) in [("standard", STANDARD), ("viewer", VIEWER)] {
		println!("\tconst {variable} = {{");
		for (input, act) in table.rows() {
			println!("\t\t\"{}\": \"{}\",", name(input), act.name());
		}
		println!("\t}};");
	}
	println!("\tconst orbitPerPixel = {ORBIT_PER_PIXEL}, zoomPerNotch = {ZOOM_PER_NOTCH};");
}
