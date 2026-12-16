use super::*;
fn range(s: &str) -> Option<Value> {
    let (a, b) = s.split_once('-').unwrap_or((s, s));
    let (a, b) = (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?);
    (a > 0 && b >= a).then(|| json!({"min":a,"max":b}))
}
impl Importer {
    pub(super) fn drop_table(&mut self, key: &str, n: &Node) -> Result<Option<String>> {
        let mut table = json!({"id":key,"attribution":"killer","delivery":"ground","entries":[]});
        // Only rows from the table declaring the roll count participate in
        // that lottery. Independent chance rows (even chance=1) stay outside.
        let mut lines = vec![];
        let own_rolls = self.rolls(n);
        let weighted = own_rolls.is_some();
        if let Some(rolls) = own_rolls {
            table["rolls"] = rolls;
        }
        for line in n.list("Drops") {
            if let Some(def) = self.tables.get(&id(&line.value)).cloned() {
                self.visited.insert(format!("drop:{}", id(&def.key)));
                self.fields(&def, &["Drops", "MinItems", "MaxItems", "TotalItems"]);
                let rolls = self.rolls(&def);
                if weighted || (rolls.is_some() && table.get("rolls").is_some()) {
                    // A DropTableDef has a single roll count and pool.
                    self.skip(line, "independent_weighted_pools");
                    continue;
                }
                let lottery = rolls.is_some();
                if let Some(rolls) = rolls {
                    table["rolls"] = rolls;
                }
                lines.extend(def.list("Drops").iter().cloned().map(|v| (v, lottery)));
            } else {
                lines.push((line.clone(), weighted));
            }
        }
        for (l, lottery) in lines {
            let words: Vec<_> = l.value.split_whitespace().collect();
            let Some(material) = words.first() else {
                self.skip(&l, "invalid_drop");
                continue;
            };
            let Some(amount) = range(words.get(1).unwrap_or(&"1")) else {
                self.skip(&l, "invalid_drop");
                continue;
            };
            let Some(p) = words
                .get(2)
                .unwrap_or(&"1")
                .parse::<f64>()
                .ok()
                .filter(|x| x.is_finite() && *x >= 0.)
            else {
                self.skip(&l, "invalid_drop");
                continue;
            };
            if words.len() > 3 {
                self.skip(&l, "invalid_drop");
                continue;
            }
            let mat = material.to_ascii_lowercase();
            if matches!(mat.as_str(), "exp" | "experience" | "xp") {
                if lottery || p != 1. || !table["xp"].is_null() {
                    self.skip(&l, "conditional_or_duplicate_xp");
                    continue;
                }
                table["xp"] = amount;
                continue;
            }
            // Do not treat opaque plugin item ids as known vanilla materials.
            let base = mat.strip_prefix("minecraft:").unwrap_or(&mat);
            let vanilla = base.chars().all(|c| c.is_ascii_lowercase() || c == '_')
                && (mat.starts_with("minecraft:")
                    || matches!(
                        base,
                        "diamond"
                            | "emerald"
                            | "amethyst_shard"
                            | "gold_ingot"
                            | "iron_ingot"
                            | "gold_nugget"
                            | "nether_star"
                            | "bone"
                            | "rotten_flesh"
                            | "copper_ingot"
                            | "apple"
                            | "stone"
                            | "coal"
                            | "blaze_rod"
                            | "ender_pearl"
                            | "redstone"
                            | "stick"
                            | "bread"
                            | "paper"
                            | "arrow"
                            | "diamond_sword"
                            | "air"
                    ));
            let item = if vanilla {
                json!({"material":format!("minecraft:{base}"),"amount":amount})
            } else {
                self.skip(&l, "approximated_drop_item");
                json!({"material":"minecraft:paper","amount":amount,"x-mm-item":material})
            };
            let entry = if lottery {
                if p == 0. {
                    self.skip(&l, "invalid_weight");
                    continue;
                }
                json!({"mode":"weighted","weight":p,"item":item})
            } else {
                if p > 1. {
                    self.skip(&l, "invalid_chance");
                    continue;
                }
                json!({"mode":"chance","chance":p,"item":item})
            };
            table["entries"].as_array_mut().unwrap().push(entry);
        }
        if array(&table["entries"]).next().is_none() && table["xp"].is_null() {
            return Ok(None);
        }
        self.drops.push(table);
        Ok(Some(key.into()))
    }
    fn rolls(&mut self, n: &Node) -> Option<Value> {
        let (row, total) = if let Some(row) = n.get("TotalItems") {
            if let Some(conflict) = n.get("MaxItems").or_else(|| n.get("MinItems")) {
                self.skip(conflict, "conflicting_rolls");
            }
            (row, row.value.clone())
        } else if let Some(row) = n.get("MaxItems") {
            (
                row,
                format!(
                    "{}-{}",
                    n.get("MinItems").map_or("1", |v| &v.value),
                    row.value
                ),
            )
        } else {
            if let Some(row) = n.get("MinItems") {
                self.skip(row, "missing_max_items");
            }
            return None;
        };
        let rolls = range(&total);
        if rolls.is_none() {
            self.skip(row, "invalid_rolls");
        }
        rolls
    }
}
