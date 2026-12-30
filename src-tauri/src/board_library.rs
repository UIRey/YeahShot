use super::*;

impl BoardLayoutFile {
    pub(super) fn all_assets(&self) -> impl Iterator<Item = &BoardItem> {
        std::iter::once(self)
            .chain(&self.others)
            .flat_map(|b| b.items.iter().chain(b.revisions.values().flatten()))
    }
    pub(super) fn forget_versions(&mut self, removed: &mut Vec<String>) {
        for id in removed.clone() {
            if let Some(old) = self.revisions.remove(&id) {
                removed.extend(old.into_iter().map(|v| v.id))
            }
        }
    }
    // Only swap known siblings. A stale layout cannot manufacture new file references.
    pub(super) fn restore_versions(&mut self, patch: &[BoardItem]) {
        if self.revisions.is_empty() {
            return;
        }
        for current in &mut self.items {
            if patch.iter().any(|p| p.id == current.id) {
                continue;
            }
            let Some(versions) = self.revisions.get_mut(&current.id) else {
                continue;
            };
            if let Some(i) = versions
                .iter()
                .position(|v| patch.iter().any(|p| p.id == v.id))
            {
                let prev = current.id.clone();
                std::mem::swap(current, &mut versions[i]);
                let history = self.revisions.remove(&prev).unwrap();
                self.revisions.insert(current.id.clone(), history);
            }
        }
    }
    fn activate(&mut self, mut next: Self) {
        next.window_bounds = self.window_bounds;
        next.always_on_top = self.always_on_top;
        next.hide_on_capture = self.hide_on_capture;
        next.last_opened = Local::now().timestamp_millis();
        next.others = std::mem::take(&mut self.others);
        let old = std::mem::replace(self, next);
        self.others.insert(0, old);
    }
}
fn fresh_id(private: bool) -> String {
    let n = NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed);
    if private {
        format!("private-{n}")
    } else {
        format!("bd-{n}")
    }
}
impl BoardStore {
    // Publish the new layout only once the originals and atomic snapshot are durable.
    fn transact<T>(
        &self,
        private: bool,
        expected: &str,
        edit: impl FnOnce(&mut BoardLayoutFile, &mut Vec<String>) -> Result<T, String>,
    ) -> Result<T, String> {
        self.ensure_loaded(private);
        self.check_layout_writable()?;
        let _writer = self.layout_writer.lock();
        let mut live = self.layout.write();
        if live.board_id != expected {
            return Err("画板已切换，请重试".into());
        }
        let mut next = live.clone();
        let mut created = vec![];
        let result = edit(&mut next, &mut created).and_then(|value| {
            if !private {
                self.write_layout_snapshot(&next)?;
            }
            Ok(value)
        });
        if result.is_ok() {
            *live = next;
            self.save_failed.store(false, Ordering::Release)
        } else {
            for id in created {
                self.delete_backing_files(&id, private)
            }
        }
        result
    }
    // Deliberate imports must never evict older captures. Validate the final
    // capacity under the same write lock as the layout and asset commit.
    pub(super) fn import_batch(
        &self,
        private: bool,
        decoded: Vec<DecodedImport>,
        anchor: Option<(f64, f64)>,
    ) -> Result<(), String> {
        self.ensure_loaded(private);
        if decoded.is_empty() {
            return Err("没有可导入的素材".into());
        }
        let board = self.layout.read().board_id.clone();
        self.transact(private, &board, move |b, created| {
            let room = MAX_BOARD_ITEMS.saturating_sub(b.items.len());
            if decoded.len() > room {
                return Err(format!("画板还可添加 {room} 项，本次未导入"));
            }
            let mut next_z = b.items.iter().map(|i| i.z_index).max().unwrap_or(0);
            let cols = if decoded.len() > 3 {
                (decoded.len() as f64).sqrt().ceil() as usize
            } else {
                decoded.len().max(1)
            };
            let mut prepared = Vec::with_capacity(decoded.len());
            let mut retained = 0usize;
            for entry in decoded {
                let id = fresh_id(private);
                let (kind, w, h, content, secondary, style, label, bytes) = match entry {
                    DecodedImport::Linked { path, gif, label } => {
                        let (w, h) =
                            image::image_dimensions(&path).map_err(|_| "图片已移除或无法读取")?;
                        let bytes = if private {
                            Some(fs::read(path).map_err(|_| "无法读取图片")?)
                        } else {
                            fs::create_dir_all(self.root_dir()).map_err(|_| "无法创建画板目录")?;
                            let dest = if gif {
                                self.gif_path(&id)
                            } else {
                                self.img_path(&id)
                            };
                            crate::platform::snapshot_file(&path, &dest)
                                .map_err(|e| e.to_string())?;
                            created.push(id.clone());
                            None
                        };
                        (
                            if gif { "gif" } else { "image" },
                            w,
                            h,
                            None,
                            None,
                            None,
                            label,
                            bytes,
                        )
                    }
                    DecodedImport::Image { width, height, png } => {
                        ("image", width, height, None, None, None, None, Some(png))
                    }
                    DecodedImport::Gif {
                        width,
                        height,
                        bytes,
                        label,
                    } => ("gif", width, height, None, None, None, label, Some(bytes)),
                    DecodedImport::Text {
                        content,
                        secondary,
                        style,
                        label,
                    } => {
                        let text: String = content.trim().chars().take(MAX_TEXT_CHARS).collect();
                        let secondary = secondary
                            .map(|x| x.trim().chars().take(MAX_TEXT_CHARS).collect::<String>())
                            .filter(|s| !s.is_empty());
                        let style = style
                            .filter(|s| {
                                matches!(
                                    s.as_str(),
                                    "note" | "code" | "link" | "color" | "translate"
                                )
                            })
                            .unwrap_or_else(|| classify_text_style(&text).to_string());
                        let (w, h) = initial_text_card_size(&text, secondary.as_deref(), &style);
                        (
                            "text",
                            w.round() as u32,
                            h.round() as u32,
                            Some(text),
                            secondary,
                            Some(style),
                            label,
                            None,
                        )
                    }
                };
                if let Some(bytes) = bytes {
                    retained += bytes.len();
                    if retained > IMPORT_MEMORY_BUDGET {
                        return Err("所选素材过大，请分批导入".into());
                    }
                    created.push(id.clone());
                    self.mem_pngs.write().insert(id.clone(), Arc::new(bytes));
                }
                let (dw, dh) = if kind == "text" {
                    (w as f64, h as f64)
                } else {
                    initial_display_size(w, h)
                };
                next_z = next_z.saturating_add(1);
                prepared.push(BoardItem {
                    id,
                    kind: kind.into(),
                    width: w,
                    height: h,
                    x: 0.,
                    y: 0.,
                    display_w: dw,
                    display_h: dh,
                    z_index: next_z,
                    depth: 1,
                    is_collage: false,
                    created_label: Local::now().format("%H:%M:%S").to_string(),
                    pinned_pos: anchor.is_some(),
                    group_id: None,
                    text_content: content,
                    text_secondary: secondary,
                    text_style: style,
                    source_label: label,
                });
            }
            // Centre the first card on the drop point. Size each row from its
            // tallest card so mixed landscape, portrait and text never overlap.
            if let Some((x, y)) = anchor {
                let left = x - prepared[0].display_w / 2.;
                let mut top = y - prepared[0].display_h / 2.;
                for row in prepared.chunks_mut(cols) {
                    let mut cursor = left;
                    let mut height = 0f64;
                    for card in row {
                        card.x = cursor;
                        card.y = top;
                        cursor += card.display_w + 24.;
                        height = height.max(card.display_h);
                    }
                    top += height + 24.;
                }
            }
            for mut item in prepared {
                if anchor.is_none() && b.arrange_mode != "auto" {
                    (item.x, item.y) = find_free_spot(&b.items, item.display_w, item.display_h);
                }
                b.items.push(item);
            }
            if anchor.is_none() && b.arrange_mode == "auto" {
                auto_pack_unpinned(&mut b.items);
            }
            Ok(())
        })
    }
    fn copy_item(&self, item: &mut BoardItem, created: &mut Vec<String>) -> Result<(), String> {
        let id = fresh_id(false);
        if item.kind != "text" {
            created.push(id.clone());
            let path = |key: &str| {
                if item.kind == "gif" {
                    self.gif_path(key)
                } else {
                    self.img_path(key)
                }
            };
            let bytes = self.mem_pngs.read().get(&item.id).cloned();
            if let Some(data) = bytes {
                self.mem_pngs.write().insert(id.clone(), data);
            } else {
                fs::copy(path(&item.id), path(&id)).map_err(|_| "无法复制素材，请检查磁盘空间")?;
            }
        }
        item.id = id;
        Ok(())
    }
    pub(super) fn remove_checked(
        &self,
        private: bool,
        board: &str,
        ids: &[String],
        clear: bool,
    ) -> Result<(), String> {
        let mut epoch = self.import_epoch.lock();
        let selected: std::collections::HashSet<_> = ids.iter().collect();
        let mut removed = vec![];
        self.transact(private, board, |b, _| {
            let matches = b
                .items
                .iter()
                .filter(|item| selected.contains(&item.id))
                .count();
            if matches != selected.len() || (clear && matches != b.items.len()) {
                return Err("画板内容已变化，请重新确认".into());
            }
            b.items.retain(|item| {
                if !selected.contains(&item.id) {
                    return true;
                }
                removed.push(item.id.clone());
                false
            });
            b.forget_versions(&mut removed);
            b.groups.retain(|g| {
                b.items
                    .iter()
                    .any(|item| item.group_id.as_ref() == Some(&g.id))
            });
            if clear {
                b.viewport = BoardViewport::default();
                b.arrange_mode = "auto".into();
            } else if b.arrange_mode == "auto" {
                auto_pack_unpinned(&mut b.items);
            }
            Ok(())
        })?;
        if clear {
            *epoch = epoch.wrapping_add(1);
        }
        for id in removed {
            self.delete_backing_files(&id, private);
        }
        Ok(())
    }

    fn manage(
        &self,
        expected: &str,
        action: &str,
        target: &str,
        name: &str,
        ids: &[String],
    ) -> Result<(), String> {
        let mut epoch = self.import_epoch.lock();
        let mut removed = vec![];
        self.transact(false, expected, |b, new| {
            let title: String = name.trim().chars().take(32).collect();
            let pos = b.others.iter().position(|v| v.board_id == target);
            match action {
                "switch" => {
                    let next = b.others.remove(pos.ok_or("画板不存在")?);
                    b.activate(next);
                }
                "create" | "duplicate" => {
                    if title.is_empty() {
                        return Err("请输入画板名称".into());
                    }
                    let mut next = BoardLayoutFile::default();
                    if action == "duplicate" {
                        let src = if target == b.board_id {
                            &*b
                        } else {
                            &b.others[pos.ok_or("画板不存在")?]
                        };
                        next.items = src.items.clone();
                        next.groups = src.groups.clone();
                        next.viewport = src.viewport.clone();
                        next.arrange_mode = src.arrange_mode.clone();
                        next.show_grid = src.show_grid;
                        for item in &mut next.items {
                            self.copy_item(item, new)?
                        }
                    }
                    next.board_id = format!(
                        "board-{}-{}",
                        Local::now().timestamp_millis(),
                        NEXT_BOARD_ID.fetch_add(1, Ordering::Relaxed)
                    );
                    next.board_name = title;
                    b.activate(next)
                }
                "rename" => {
                    if title.is_empty() {
                        return Err("请输入画板名称".into());
                    }
                    let board = if target == b.board_id {
                        b
                    } else {
                        &mut b.others[pos.ok_or("画板不存在")?]
                    };
                    board.board_name = title;
                }
                "delete" => {
                    let old = b.others.remove(pos.ok_or("请先切换到其他画板")?);
                    removed.extend(old.all_assets().map(|i| i.id.clone()));
                }
                "move" | "copy" => {
                    let mut items: Vec<_> = b
                        .items
                        .iter()
                        .filter(|i| ids.contains(&i.id))
                        .cloned()
                        .collect();
                    if items.is_empty() || items.len() != ids.len() {
                        return Err("请重新选择素材".into());
                    }
                    let dst = &mut b.others[pos.ok_or("请选择其他画板")?];
                    if dst.items.len() + items.len() > MAX_BOARD_ITEMS {
                        return Err("目标画板空间不足".into());
                    }
                    for mut item in items.drain(..) {
                        if action == "copy" {
                            self.copy_item(&mut item, new)?
                        } else if let Some(v) = b.revisions.remove(&item.id) {
                            dst.revisions.insert(item.id.clone(), v);
                        }
                        item.group_id = None;
                        item.pinned_pos = false;
                        (item.x, item.y) =
                            find_free_spot(&dst.items, item.display_w, item.display_h);
                        item.z_index = dst.items.iter().map(|i| i.z_index).max().unwrap_or(0).saturating_add(1);
                        dst.items.push(item);
                    }
                    if dst.arrange_mode == "auto" {
                        auto_pack_unpinned(&mut dst.items)
                    }
                    if action == "move" {
                        b.items.retain(|i| !ids.contains(&i.id));
                        b.groups
                            .retain(|g| b.items.iter().any(|i| i.group_id.as_ref() == Some(&g.id)));
                        if b.arrange_mode == "auto" {
                            auto_pack_unpinned(&mut b.items)
                        }
                    }
                }
                _ => return Err("未知画板操作".into()),
            }
            Ok(())
        })?;
        if matches!(action, "switch" | "create" | "duplicate") {
            *epoch = epoch.wrapping_add(1);
        }
        for id in removed {
            self.delete_backing_files(&id, false)
        }
        Ok(())
    }

    pub(crate) fn finish_cutout(
        &self,
        private: bool,
        board: &str,
        id: &str,
        replace: bool,
        bounds: (u32, u32, u32, u32),
        png: Vec<u8>,
    ) -> Result<String, String> {
        let mut expired = None;
        let key = self.transact(private, board, |b, created| {
            let at = b
                .items
                .iter()
                .position(|i| i.id == id && i.kind == "image")
                .ok_or("原图已移除")?;
            if !replace && b.items.len() >= MAX_BOARD_ITEMS {
                return Err("画板已满，请先保存图片".into());
            }
            let old = b.items[at].clone();
            let mut image = old.clone();
            let (x, y, w, h) = bounds;
            let sx = old.display_w / old.width.max(1) as f64;
            let sy = old.display_h / old.height.max(1) as f64;
            image.width = w;
            image.height = h;
            image.display_w = sx * w as f64;
            image.display_h = sy * h as f64;
            image.is_collage = false;
            let key = fresh_id(private);
            image.id = key.clone();
            created.push(key.clone());
            self.mem_pngs.write().insert(key.clone(), Arc::new(png));
            if replace {
                image.x += sx * x as f64;
                image.y += sy * y as f64;
                let mut history = b.revisions.remove(id).unwrap_or_default();
                history.push(old);
                if history.len() > 40 {
                    expired = Some(history.remove(0).id);
                }
                b.revisions.insert(key.clone(), history);
                b.items[at] = image;
            } else {
                image.group_id = None;
                image.pinned_pos = false;
                image.z_index = b.items.iter().map(|i| i.z_index).max().unwrap_or(0).saturating_add(1);
                let (w, h) = (image.display_w, image.display_h);
                let (ox, oy) = (old.x, old.y);
                let candidates = [
                    (ox + old.display_w + 24., oy),
                    (ox, oy + old.display_h + 24.),
                    (ox - w - 24., oy),
                    (ox, oy - h - 24.),
                ];
                (image.x, image.y) = candidates
                    .into_iter()
                    .find(|&(a, c)| {
                        b.items.iter().all(|i| {
                            a + w <= i.x
                                || c + h <= i.y
                                || a >= i.x + i.display_w
                                || c >= i.y + i.display_h
                        })
                    })
                    .unwrap_or_else(|| find_free_spot(&b.items, w, h));
                b.items.insert(at + 1, image);
                if b.arrange_mode == "auto" {
                    auto_pack_unpinned(&mut b.items)
                }
            }
            Ok(key)
        })?;
        if let Some(id) = expired {
            self.delete_backing_files(&id, private)
        }
        Ok(key)
    }
}

#[tauri::command]
pub async fn board_library(
    app: AppHandle,
    window: tauri::WebviewWindow,
    board_id: String,
    action: String,
    target: Option<String>,
    name: Option<String>,
    ids: Option<Vec<String>>,
) -> Result<serde_json::Value, String> {
    if window.label() != "settings" {
        return Err("请在主窗口操作".into());
    }
    tauri::async_runtime::spawn_blocking(move||{
        let state=app.state::<AppState>();
        if state.settings.read().incognito_mode{return Err("无痕模式下仅使用临时画板".to_owned())}
        let store=state.board_for(false);
        store.ensure_loaded(false);
        if action!="list"{
            store.manage(&board_id,&action,target.as_deref().unwrap_or(""),name.as_deref().unwrap_or(""),&ids.unwrap_or_default())?;
            if state.settings.read().incognito_mode{return Err("画板已切换".into())}
            emit_board_updated(&app,&state);
        }
        if state.settings.read().incognito_mode{return Err("画板已切换".into())}
        let live=store.layout.read();
        let cards:Vec<_>=std::iter::once(&*live).chain(&live.others).map(|b|{
            let covers:Vec<_>=b.items.iter().rev().filter(|i|i.kind!="text").take(4).map(|i|&i.id).collect();
            let note=b.items.iter().find_map(|i|i.text_content.as_ref()).map(|v|v.chars().take(70).collect::<String>());
            serde_json::json!({"id":b.board_id,"name":b.board_name,"count":b.items.len(),"covers":covers,"note":note,"time":b.last_opened})
        }).collect();
        drop(live);
        if action=="list"{return Ok(serde_json::json!({"cards":cards}))}
        Ok(serde_json::json!({"cards":cards,"state":store.state_dto(false)}))
    }).await.map_err(|e|e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn store(name: &str) -> BoardStore {
        BoardStore::open_at(std::env::temp_dir().join(format!(
            "ys-{}-{}-{}",
            name,
            std::process::id(),
            Local::now().timestamp_nanos_opt().unwrap()
        )))
    }
    fn patch(board_id: &str, item: BoardItem) -> BoardLayoutPatch {
        BoardLayoutPatch {
            board_id: board_id.into(),
            incognito: false,
            items: vec![item],
            groups: vec![],
            viewport: BoardViewport::default(),
            arrange_mode: "free".into(),
            show_grid: true,
            always_on_top: false,
            hide_on_capture: true,
        }
    }
    #[test]
    fn invalid_snapshot_recovers_but_future_schema_is_never_downgraded() {
        let b = store("schema");
        b.push_text("keep".into(), None, None, None, None, false);
        let good = fs::read(b.layout_path()).unwrap();
        let mut duplicate: serde_json::Value = serde_json::from_slice(&good).unwrap();
        let item = duplicate["items"][0].clone();
        duplicate["items"].as_array_mut().unwrap().push(item);
        for bad in [b"{}".to_vec(), serde_json::to_vec(&duplicate).unwrap()] {
            fs::write(b.layout_path(), bad).unwrap();
            let reopened = BoardStore::open_at(b.root_dir());
            assert_eq!(reopened.count(false), 1);
            assert_eq!(fs::read(b.layout_path()).unwrap(), good);
        }
        let future = br#"{"version":99,"items":{"newFormat":true}}"#;
        fs::write(b.layout_path(), future).unwrap();
        let newer = BoardStore::open_at(b.root_dir());
        assert!(newer.state_dto(false).load_failed);
        assert!(newer.try_persist_layout(false).is_err());
        assert_eq!(fs::read(b.layout_path()).unwrap(), future);
        assert_eq!(fs::read(b.root_dir().join("layout.backup.json")).unwrap(), good);
        fs::remove_dir_all(b.root_dir()).unwrap();
    }

    #[test]
    fn reject_corrupt_layout_edits_without_changing_live_or_saved_cards() {
        let b = store("edit-validation");
        let card = b.push_image(12, 9, vec![123], 1, false, None, false);
        let good = fs::read(b.layout_path()).unwrap();
        let mut duplicate = patch("default", card.clone());
        duplicate.items.push(card.clone());
        assert!(b.apply_layout_patch(duplicate, false).is_err());
        let mut bad = patch("default", card.clone());
        bad.items[0].display_w = 0.0;
        assert!(b.apply_layout_patch(bad, false).is_err());
        assert_eq!(b.count(false), 1);
        assert_eq!(fs::read(b.layout_path()).unwrap(), good);
        assert_eq!(fs::read(b.root_dir().join("layout.backup.json")).unwrap(), good);
        let mut resized = patch("default", card);
        resized.items[0].display_w = 120.0;
        resized.items[0].width = 120;
        resized.items[0].kind = "text".into();
        resized.items[0].z_index = i32::MAX;
        b.apply_layout_patch(resized, false).unwrap();
        let current = b.state_dto(false).items.remove(0);
        assert_eq!(current.kind, "image");
        assert_eq!(current.width, 12);
        assert_eq!(current.display_w, 120.0);
        b.push_text("next".into(), None, None, None, None, false);
        assert_eq!(BoardStore::open_at(b.root_dir()).count(false), 2);
        fs::remove_dir_all(b.root_dir()).unwrap();
    }

    #[test]
    fn switch_copy_move_delete_restart() {
        let b = store("switch");
        let image = b.push_image(12, 9, vec![123], 1, false, None, false);
        assert!(b.shared_media(&image.id, BoardLod::Mid, false).is_some());
        b.manage("default", "create", "", "B", &[]).unwrap();
        assert!(b.shared_media(&image.id, BoardLod::Mid, false).is_none());
        let second = b.state_dto(false).board_id;
        assert_eq!(b.count(false), 0);
        assert!(b
            .apply_layout_patch(patch("default", image.clone()), false)
            .is_err());
        assert_eq!(
            b.shared_media(&image.id, BoardLod::Low, false)
                .unwrap()
                .0
                .as_slice(),
            &[123]
        );
        assert!(b.shared_media(&image.id, BoardLod::Full, false).is_none());
        b.manage(&second, "switch", "default", "", &[]).unwrap();
        b.manage(
            "default",
            "copy",
            &second,
            "",
            std::slice::from_ref(&image.id),
        )
        .unwrap();
        b.manage(
            "default",
            "move",
            &second,
            "",
            std::slice::from_ref(&image.id),
        )
        .unwrap();
        assert_eq!(b.count(false), 0);
        b.manage("default", "switch", &second, "", &[]).unwrap();
        let b = BoardStore::open_at(b.root_dir());
        assert_eq!(b.state_dto(false).board_id, second);
        let items = b.state_dto(false).items;
        assert_eq!(items.len(), 2);
        assert_ne!(items[0].id, items[1].id);
        b.manage(&second, "duplicate", &second, "C", &[]).unwrap();
        let third = b.state_dto(false).board_id;
        b.manage(&third, "delete", &second, "", &[]).unwrap();
        assert!(!b.img_path(&image.id).exists());
        for i in b.state_dto(false).items {
            assert_eq!(b.read_png_bytes(&i.id, false, false).unwrap(), vec![123])
        }
        fs::remove_dir_all(b.root_dir()).unwrap();
    }
    #[test]
    fn cutout_replace_undo_redo_and_clear() {
        let b = store("versions");
        let old = b.push_image(100, 100, vec![1], 1, false, Some((50., 50.)), false);
        let result = b
            .finish_cutout(false, "default", &old.id, true, (10, 12, 50, 40), vec![2])
            .unwrap();
        let edited = b.get_item(&result, false).unwrap();
        assert_eq!(
            b.state_dto(false).revision_owners.get(&old.id),
            Some(&result)
        );
        assert!((edited.x - old.x - old.display_w * 0.1).abs() < 0.01);
        b.apply_layout_patch(patch("default", old.clone()), false)
            .unwrap();
        assert_eq!(b.count(false), 1);
        assert_eq!(
            b.state_dto(false).revision_owners.get(&result),
            Some(&old.id)
        );
        assert_eq!(b.read_png_bytes(&old.id, false, false).unwrap(), vec![1]);
        b.apply_layout_patch(patch("default", edited.clone()), false)
            .unwrap();
        assert_eq!(b.read_png_bytes(&edited.id, false, false).unwrap(), vec![2]);
        let addition = b
            .finish_cutout(false, "default", &result, false, (0, 0, 50, 40), vec![3])
            .unwrap();
        assert!(b.get_item(&addition, false).unwrap().x > edited.x);
        let b = BoardStore::open_at(b.root_dir());
        assert_eq!(b.count(false), 2);
        b.clear_all(false);
        assert!(b.state_dto(false).revision_owners.is_empty());
        assert!(!b.img_path(&old.id).exists());
        fs::remove_dir_all(b.root_dir()).unwrap();
    }
    #[test]
    fn manual_import_preserves_cards_and_rolls_back_on_failure() {
        let b = store("manual-import");
        let entry = || DecodedImport::Image {
            width: 500,
            height: 600,
            png: vec![33],
        };
        let original = b.push_image(8, 8, vec![1], 1, false, None, false);
        assert!(b
            .import_batch(false, (0..MAX_BOARD_ITEMS).map(|_| entry()).collect(), None)
            .is_err());
        assert_eq!(b.count(false), 1);
        fs::create_dir(b.root_dir().join("layout.json.tmp")).unwrap();
        assert!(b.import_batch(false, vec![entry(), entry()], None).is_err());
        assert_eq!(b.count(false), 1);
        assert!(b.root_dir().join("layout.backup.json").is_file());
        assert_eq!(fs::read_dir(b.root_dir()).unwrap().count(), 4);
        fs::remove_dir(b.root_dir().join("layout.json.tmp")).unwrap();
        b.import_batch(
            false,
            vec![entry(), entry(), entry(), entry()],
            Some((50., 60.)),
        )
        .unwrap();
        let reopened = BoardStore::open_at(b.root_dir());
        let items = reopened.state_dto(false).items;
        assert_eq!(items.len(), 5);
        assert_eq!(original.id, items[0].id);
        assert!(items[2].x >= items[1].x + items[1].display_w);
        assert!(items[3].y >= items[1].y + items[1].display_h);
        assert_eq!(
            reopened.read_png_bytes(&items[4].id, false, false).unwrap(),
            vec![33]
        );
        fs::remove_dir_all(b.root_dir()).unwrap();
    }
    #[test]
    fn linked_import_survives_source_removal_and_rolls_back_missing_files() {
        let b = store("linked-batch");
        fs::create_dir_all(b.root_dir()).unwrap();
        let src = b.root_dir().join("sample.png");
        let pixels = vec![11, 22, 33, 127];
        let png = commands::encode_rgba_to_png_bytes(&pixels, 1, 1).unwrap();
        fs::write(&src, &png).unwrap();
        let entry = || DecodedImport::Linked {
            path: src.clone(),
            gif: false,
            label: None,
        };
        let missing = DecodedImport::Linked {
            path: b.root_dir().join("missing.png"),
            gif: false,
            label: None,
        };
        assert!(b.import_batch(false, vec![entry(), missing], None).is_err());
        assert_eq!(b.count(false), 0);
        assert_eq!(fs::read_dir(b.root_dir()).unwrap().count(), 1);
        b.import_batch(false, vec![entry()], None).unwrap();
        fs::write(&src, b"edited in place").unwrap();
        fs::remove_file(src).unwrap();
        let card = b.state_dto(false).items.remove(0);
        assert_eq!(b.read_png_bytes(&card.id, false, false).unwrap(), png);
        fs::remove_dir_all(b.root_dir()).unwrap();
    }

    #[test]
    fn folder_limit_and_corrupt_files_are_reported() {
        let b = store("folder-report");
        fs::create_dir_all(b.root_dir()).unwrap();
        let text = b.root_dir().join("a.txt");
        fs::write(&text, "ok").unwrap();
        let broken = b.root_dir().join("b.png");
        fs::write(&broken, "bad").unwrap();
        let mut paths = vec![text; MAX_DIR_IMPORT_FILES + 1];
        paths[0] = broken;
        let (items, report) = decode_batch(paths).unwrap();
        assert_eq!(items.len(), MAX_DIR_IMPORT_FILES - 1);
        assert!(report.truncated);
        assert_eq!(report.skipped, 1);
        fs::remove_dir_all(b.root_dir()).unwrap();
    }
    #[test]
    fn stale_imports_and_clear_requests_are_rejected() {
        let b = store("guarded");
        let a = b.push_image(10, 10, vec![1], 1, false, None, false);
        let epoch = *b.import_epoch.lock();
        let ids = vec![a.id.clone()];
        b.manage("default", "create", "", "new", &[]).unwrap();
        let second = b.state_dto(false).board_id;
        assert!(b.remove_checked(false, "default", &ids, true).is_err());
        b.manage(&second, "switch", "default", "", &[]).unwrap();
        assert!(b.import_guard(epoch).is_err());
        let epoch = *b.import_epoch.lock();
        let extra = b.push_image(10, 10, vec![2], 1, false, None, false);
        assert!(b.remove_checked(false, "default", &ids, true).is_err());
        assert_eq!(b.count(false), 2);
        b.remove_checked(false, "default", &[extra.id], false)
            .unwrap();
        assert!(b.import_guard(epoch).is_ok());
        fs::create_dir(b.root_dir().join("layout.json.tmp")).unwrap();
        assert!(b.remove_checked(false, "default", &ids, true).is_err());
        assert_eq!(b.count(false), 1);
        assert_eq!(b.read_png_bytes(&a.id, false, false).unwrap(), vec![1]);
        fs::remove_dir(b.root_dir().join("layout.json.tmp")).unwrap();
        b.remove_checked(false, "default", &ids, true).unwrap();
        assert!(b.import_guard(epoch).is_err());
        assert_eq!(BoardStore::open_at(b.root_dir()).count(false), 0);
        assert!(!b.img_path(&a.id).exists());
        fs::remove_dir_all(b.root_dir()).unwrap();
    }

    #[test]
    fn failed_switch_keeps_board_and_assets() {
        let b = store("rollback");
        let image = b.push_image(10, 10, vec![9], 1, false, None, false);
        fs::create_dir(b.root_dir().join("layout.json.tmp")).unwrap();
        assert!(b
            .manage("default", "duplicate", "default", "broken", &[])
            .is_err());
        assert!(b
            .finish_cutout(false, "default", &image.id, true, (0, 0, 10, 10), vec![0])
            .is_err());
        assert_eq!(b.state_dto(false).board_id, "default");
        assert_eq!(b.read_png_bytes(&image.id, false, false).unwrap(), vec![9]);
        assert!(b.root_dir().join("layout.backup.json").is_file());
        assert_eq!(fs::read_dir(b.root_dir()).unwrap().count(), 4);
        fs::remove_dir_all(b.root_dir()).unwrap();
    }
}
