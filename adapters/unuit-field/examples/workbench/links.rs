//! Data and layout inspector. Names are inert, never Rust expressions.
use super::*;
fn suggestions(m: &Studio) -> impl Iterator<Item = &str> {
	m.doc
		.nodes
		.iter()
		.filter(|n| n.id != m.doc.selected && !matches!(n.kind, Action | Primary | Group) && !n.link.is_empty())
		.map(|n| n.link.as_str())
		.take(4)
}
fn panel(m: &Studio) -> Form<Id> {
	let n = m.doc.current();
	let row = n.rows.get(m.row);
	let mut controls = vec![
		Input::new(
			310,
			match n.kind {
				Group => "split-x / stack:640 / fold:640",
				Action | Primary => "command@key",
				_ => "モデルキー",
			},
		)
		.initial(Editor::new(n.link.clone()).unwrap())
		.build()
		.full_row(),
	];
	let w = &n.wiring;
	if !m.rows_open {
		let mut input =
			|id, title, v: &String| controls.push(Input::new(id, title).initial(Editor::new(v.clone()).unwrap()).build().full_row());
		if !matches!(n.kind, Group | Action | Primary) {
			input(313, "構造体.メンバー", &w.member)
		}
		if !n.kind.default_label().is_empty() {
			input(317, "入力欄のラベル", &n.input_label)
		}
		if n.kind == Group {
			input(
				318,
				"列の最小幅 dip（56以上）",
				&if n.preset >= 56 { n.preset.to_string() } else { String::new() },
			);
		}
		input(314, "追加の依存キー  /  , 区切り", &w.watch);
		if matches!(n.kind, Action | Primary) {
			input(315, "page:2  /  window:2:1", &w.destination)
		}
		if n.data() {
			input(316, "行の型", &w.item)
		}
	}
	if n.data() && m.rows_open {
		for (id, title, value) in [
			(311, "名前", row.map(|r| r.name.clone())),
			(312, if n.tree_data() { "階層 0–32" } else { "状態" }, row.map(|r| r.detail.clone())),
		] {
			controls.push(
				Input::new(id, title)
					.initial(Editor::new(value.unwrap_or_default()).unwrap())
					.build()
					.full_row(),
			)
		}
	}
	for (k, label) in [
		(301, "適用"),
		(302, "閉じる"),
		(303, "‹ 前"),
		(304, "次 ›"),
		(305, "末尾追加"),
		(306, "行削除"),
		(307, "↑ 上へ"),
		(308, "↓ 下へ"),
	] {
		if k <= 302 || n.data() && m.rows_open {
			controls.push(unuit_field::Action::new(k, label).build())
		}
	}
	if n.data() {
		controls.push(
			unuit_field::Action::new(320, if m.rows_open { "接続へ" } else { "行を編集" })
				.build()
				.full_row(),
		)
	}
	if matches!(n.kind, Action | Primary) {
		for (k, title) in [(321, "ページへ"), (322, "別窓へ")] {
			controls.push(unuit_field::Action::new(k, title).build())
		}
	}
	if n.kind == Slider {
		controls.push(
			unuit_field::Action::new(
				309,
				if n.label == "音量" {
					"感度 0–200% に変更"
				} else {
					"音量 0–100% に変更"
				},
			)
			.build()
			.full_row(),
		)
	}
	if !m.repairs.is_empty() && !m.rows_open {
		for (i, key) in m.repairs.iter().take(4).enumerate() {
			controls.push(unuit_field::Action::new(340 + i as Id, format!("→ {key}")).build().full_row())
		}
	} else if !n.data() {
		for (i, key) in suggestions(m).enumerate() {
			controls.push(unuit_field::Action::new(330 + i as Id, format!("± {key}")).build())
		}
	}
	let mut f = Form::new(controls).unwrap();
	f.columns(8., [Track::fill(1); 2]).unwrap();
	f
}
fn repair_choices(m: &Studio) -> Result<Vec<String>, String> {
	let Some(path) = &m.schema else { return Ok(vec![]) };
	let s = project::read(path, false)?;
	let fields = project::Project::model_fields(&s)?;
	Ok(project::Project::candidates(&m.doc, m.doc.selected, &fields))
}
pub(super) fn edit(m: &mut Studio, f: &mut Form<Id>, k: Id) {
	if m.previous.is_none() {
		m.repairs = match repair_choices(m) {
			Ok(v) => v,
			Err(e) => {
				m.status = e;
				return;
			}
		};
		m.row = 0;
		m.rows_open = m.doc.current().data();
		m.previous = Some(std::mem::replace(f, panel(m)));
		m.status = "適用で確定   /   行移動・閉じるで未適用の入力を破棄".into();
		return;
	}
	if matches!(k, 30 | 302) {
		*f = m.previous.take().unwrap();
		m.status = "編集に戻りました".into();
		return;
	}
	if (340..344).contains(&k) {
		if let Some(key) = m.repairs.get((k - 340) as usize)
			&& let Some(field) = f.field_mut(313)
		{
			field.clear();
			field.insert(key).unwrap();
			m.status = format!("{key} を仮選択  /  適用で確定");
		}
		return;
	}
	if k == 301
		&& let Some(field) = f.field(313)
		&& m.repairs.iter().any(|p| p == field.value())
		&& !repair_choices(m).is_ok_and(|v| v.iter().any(|p| p == field.value()))
	{
		m.status = "モデルが変更されました。接続を開き直してください".into();
		return;
	}
	if (330..334).contains(&k) {
		if let Some(key) = suggestions(m).nth((k - 330) as usize)
			&& let Some(field) = f.field_mut(314)
		{
			let mut keys: Vec<_> = field.value().split(',').map(str::trim).filter(|v| !v.is_empty()).collect();
			if keys.contains(&key) {
				keys.retain(|&v| v != key)
			} else {
				keys.push(key)
			}
			let next = keys.join(",");
			if Editor::new(next.clone()).is_ok() {
				field.clear();
				field.insert(&next).unwrap();
			}
		}
		return;
	}
	if k == 320 {
		m.rows_open = !m.rows_open;
		*f = panel(m);
		m.status = "適用で接続図を更新   /   切替時は未適用の入力を破棄".into();
		return;
	}
	if matches!(k, 321 | 322) {
		if let Some(field) = f.field_mut(315) {
			field.clear();
			field.insert(if k == 321 { "page:2" } else { "window:2:1" }).unwrap();
		}
		return;
	}
	let old = m.doc.clone();
	let n = m.doc.current_mut();
	let i = m.row;
	let len = n.rows.len();
	match k {
		309 if n.kind == Slider => {
			if n.value > 100 {
				m.status = "先に初期値を100以下にしてください".into();
				return;
			}
			n.label = if n.label == "音量" { "感度" } else { "音量" }.into();
		}
		301 | 305 => {
			if n.kind == Group
				&& let Some(v) = f.field(318)
			{
				let t = v.value().trim();
				if t.is_empty() {
					if n.preset >= 56 {
						n.preset = 0
					}
				} else if let Some(w) = t.parse::<u16>().ok().filter(|v| *v >= 56) {
					n.preset = w
				} else {
					m.status = "最小幅は56以上の整数".into();
					return;
				}
			}
			n.link = f.field(310).unwrap().value().into();
			if !m.rows_open {
				let value = |id| f.field(id).map_or("", |v| v.value()).trim().to_string();
				if !n.kind.default_label().is_empty() {
					n.input_label = value(317);
				}
				n.wiring = Wiring {
					member: value(313),
					watch: value(314).split(',').map(str::trim).collect::<Vec<_>>().join(","),
					destination: value(315),
					item: value(316),
				};
			}
			if n.data() && m.rows_open {
				if k == 305 {
					if len >= 256 || m.next >= 1_000_000_000 {
						m.status = "行数または ID 上限".into();
						*n = old.current().clone();
						return;
					}
					while n.rows.iter().any(|r| r.id == m.next) {
						m.next += 1
					}
					if m.next >= 1_000_000_000 {
						*n = old.current().clone();
						m.status = "ID 上限".into();
						return;
					}
					m.row = len;
					n.rows.push(Row {
						id: m.next,
						name: String::new(),
						detail: String::new(),
					});
					m.next += 1
				}
				if let Some(r) = n.rows.get_mut(m.row) {
					r.name = f.field(311).unwrap().value().into();
					r.detail = f.field(312).unwrap().value().into()
				}
			}
		}
		303 | 307 if i > 0 => {
			m.row -= 1;
			if k == 307 {
				n.rows.swap(i, m.row)
			}
		}
		304 | 308 if i + 1 < len => {
			m.row += 1;
			if k == 308 {
				n.rows.swap(i, m.row)
			}
		}
		306 if i < len => {
			n.rows.remove(i);
			m.row = i.min(n.rows.len().saturating_sub(1))
		}
		_ => return,
	}
	if Document::parse(&m.doc.encode(m.next)).is_none()
		|| m.doc.current().input_label.len() > MAX_LABEL
		|| m.doc.current().input_label.contains(['\t', '\r', '\n'])
		|| !m.doc.current().valid_links()
		|| m.doc.connections().is_err()
		|| m.doc.encode(m.next).len() > 2_000_000
	{
		m.doc = old;
		m.row = i;
		m.status = "接続名・構造体・依存キー・遷移先・行データを確認してください".into();
		return;
	}
	m.record(old);
	if k == 301 {
		m.repairs.clear();
	}
	*f = panel(m);
	m.status = format!(
		"#{}    {}    /    行 ID {:?}",
		m.doc.selected,
		m.doc.current().link,
		m.doc.current().rows.get(m.row).map(|r| r.id)
	)
}
