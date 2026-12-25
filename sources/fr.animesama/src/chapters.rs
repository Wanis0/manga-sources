use crate::{BASE_URL, get_html, series_url};
use aidoku::{
	Chapter, HashMap, Result,
	alloc::{String, Vec, string::ToString, vec},
	helpers::uri::encode_uri_component,
	imports::{html::Document, net::Request},
	prelude::*,
};

/// The name and path of every scan listed in a script, from `panneauScan("name", "path")`.
fn scan_panels(script: &str) -> Vec<(&str, &str)> {
	script
		.split("panneauScan(\"")
		.skip(1)
		.filter_map(|rest| {
			// names can contain parentheses
			let mut parts = rest.split('"');
			let name = parts.next()?;
			let path = parts.nth(1)?;
			Some((name, path))
		})
		.collect()
}

fn unquote(text: &str) -> &str {
	text.trim().trim_matches(['"', '\''])
}

/// Remove comments, since they contain examples of the functions that are used to list chapters.
fn without_comments(script: &str) -> String {
	let mut result = String::new();
	let mut rest = script;
	while let Some((before, after)) = rest.split_once("/*") {
		result.push_str(before);
		rest = after.split_once("*/").map(|(_, rest)| rest).unwrap_or("");
	}
	result.push_str(rest);
	result
}

fn scripts(html: &Document, function: &str) -> String {
	html.select("script")
		.map(|scripts| {
			scripts
				.filter_map(|script| {
					script
						.data()
						.filter(|data| !data.is_empty())
						.or_else(|| script.html())
				})
				.filter(|script| script.contains(function))
				.map(|script| without_comments(&script))
				.collect::<Vec<_>>()
				.join("\n")
		})
		.unwrap_or_default()
}

/// The number of pages in each of the folders of a work. Folders are numbered from 1.
pub fn get_page_counts(work: &str) -> Result<HashMap<String, i32>> {
	let url = format!(
		"{BASE_URL}/s2/scans/get_nb_chap_et_img.php?oeuvre={}",
		encode_uri_component(work)
	);
	// an error is returned as an object with a string when the work doesn't exist
	Ok(Request::get(url)?
		.header("Referer", BASE_URL)
		.json_owned::<HashMap<String, i32>>()
		.unwrap_or_default())
}

/// The names of the chapters in order, where the first is in the folder "1".
///
/// Follows the functions that are used by the website: titles without any only have regular chapters.
pub fn chapter_names(script: &str, folder_count: i32) -> Vec<String> {
	let mut names: Vec<String> = Vec::new();
	let mut special_count = 0;
	let mut is_custom = false;
	for command in script.split(';') {
		let command = command.trim();
		// a command can follow the start of a function
		let command = command.rsplit(['{', '\n']).next().unwrap_or(command).trim();
		let Some((function, arguments)) = command
			.strip_suffix(')')
			.and_then(|command| command.split_once('('))
		else {
			continue;
		};
		match function {
			"resetListe" => {
				is_custom = true;
				names.clear();
			}
			"creerListe" => {
				if let Some((start, end)) = arguments.split_once(',')
					&& let (Ok(start), Ok(end)) =
						(start.trim().parse::<i32>(), end.trim().parse::<i32>())
				{
					names.extend((start..=end).map(|number| number.to_string()));
				}
			}
			"newSP" | "newSPF" => {
				names.push(unquote(arguments).into());
				special_count += 1;
			}
			"finirListe" => {
				if let Ok(start) = arguments.trim().parse::<i32>() {
					names.extend(
						(start..=folder_count - special_count).map(|number| number.to_string()),
					);
				}
			}
			_ => {}
		}
	}
	if !is_custom || names.is_empty() {
		names = (1..=folder_count)
			.map(|number| number.to_string())
			.collect();
	}
	names
}

pub fn get_chapters(slug: &str, html: &Document) -> Result<Vec<Chapter>> {
	let script = scripts(html, "panneauScan(");
	let panels = scan_panels(&script)
		.into_iter()
		// english versions are in "scan/va"
		.filter(|(_, path)| path.contains("scan") && !path.contains("/va"))
		.map(|(name, path)| {
			let name = name.replace("Scans", "").replace(['(', ')'], "");
			(String::from(name.trim()), path)
		})
		.collect::<Vec<_>>();

	let mut chapters: Vec<(i32, Chapter)> = Vec::new();
	for (version, path) in &panels {
		let url = format!("{}{path}/", series_url(slug));
		let Ok(html) = get_html(&url) else { continue };
		// folders can have spaces at the end of their name
		let Some(work) = html
			.select_first("#titreOeuvre")
			.and_then(|title| title.untrimmed_text())
		else {
			continue;
		};
		let page_counts = get_page_counts(&work)?;
		let folder_count = page_counts
			.keys()
			.filter_map(|folder| folder.parse::<i32>().ok())
			.max()
			.unwrap_or_default();
		let names = chapter_names(&scripts(&html, "resetListe("), folder_count);
		for (index, name) in names.into_iter().enumerate() {
			let folder = index as i32 + 1;
			// not uploaded yet
			if page_counts.get(&folder.to_string()).copied().unwrap_or(0) <= 0 {
				continue;
			}
			let chapter_number = name.parse::<f32>().ok();
			chapters.push((
				folder,
				Chapter {
					key: format!("{work}/{folder}"),
					title: chapter_number.is_none().then_some(name),
					chapter_number,
					scanlators: (!version.is_empty()).then(|| vec![version.clone()]),
					url: Some(url.clone()),
					..Default::default()
				},
			));
		}
	}
	chapters.sort_by_key(|(folder, _)| core::cmp::Reverse(*folder));
	Ok(chapters.into_iter().map(|(_, chapter)| chapter).collect())
}

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn names() {
		assert_eq!(chapter_names("", 3), ["1", "2", "3"]);
		assert_eq!(
			chapter_names(
				"$(document).ready(function(){\n\tresetListe();\n creerListe(1, 2);newSP(2.5);newSPF(\"Bonus\");finirListe(3);});",
				6
			),
			["1", "2", "2.5", "Bonus", "3", "4"]
		);
	}

	#[aidoku_test]
	fn comments() {
		let script = without_comments(
			"/* panneauScan(\"nom\", \"url\"); */ panneauScan(\"Scans (couleur)\", \"scan/vf\");",
		);
		assert_eq!(scan_panels(&script), [("Scans (couleur)", "scan/vf")]);
	}
}
