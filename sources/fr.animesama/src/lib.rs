#![no_std]
use aidoku::{
	Chapter, ContentRating, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider,
	Listing, ListingProvider, Manga, MangaPageResult, MangaStatus, Page, PageContent, PageContext,
	Result, Source, Viewer,
	alloc::{String, Vec, string::ToString},
	helpers::uri::{QueryParameters, encode_uri_component},
	imports::{html::Document, net::Request, std::send_partial_result},
	prelude::*,
};

mod chapters;

const BASE_URL: &str = "https://anime-sama.tv";

const SORT_OPTIONS: [&str; 6] = [
	"pertinence",
	"titre",
	"ajout",
	"recent",
	"chapitres",
	"note",
];

struct AnimeSama;

/// The slug of a series from any of its urls, e.g. "one-piece" for "/catalogue/one-piece/scan/vf/".
fn series_slug(url: &str) -> Option<&str> {
	let slug = url.split_once("/catalogue/")?.1;
	let slug = slug.split(['/', '?', '#']).next()?;
	(!slug.is_empty()).then_some(slug)
}

fn series_url(slug: &str) -> String {
	format!("{BASE_URL}/catalogue/{slug}/")
}

fn get_html(url: &str) -> Result<Document> {
	Ok(Request::get(url)?
		.header("Accept-Language", "fr-FR")
		.header("Referer", BASE_URL)
		.html()?)
}

fn parse_entries(html: &Document, selector: &str) -> Vec<Manga> {
	html.select(selector)
		.map(|cards| {
			cards
				.filter_map(|card| {
					let link = card.select_first("a.as-carte-lien")?.attr("href")?;
					let slug = series_slug(&link)?;
					Some(Manga {
						key: slug.into(),
						title: card.select_first(".as-carte-titre")?.text()?,
						cover: card
							.select_first(".as-carte-image img")
							.and_then(|img| img.attr("abs:src")),
						..Default::default()
					})
				})
				.collect()
		})
		.unwrap_or_default()
}

fn get_catalogue(params: &QueryParameters) -> Result<MangaPageResult> {
	let html = get_html(&format!("{BASE_URL}/catalogue/?{params}"))?;
	Ok(MangaPageResult {
		entries: parse_entries(&html, "#list_catalog > .as-carte"),
		has_next_page: html
			.select_first("#list_pagination .pagi-actuelle + a")
			.is_some(),
	})
}

fn catalogue_params(page: i32) -> QueryParameters {
	let mut params = QueryParameters::new();
	params.push("type[]", Some("Scans"));
	params.push("page", Some(&page.to_string()));
	params
}

fn parse_details(html: &Document, manga: &mut Manga) {
	if let Some(title) = html
		.select_first("h1#titreOeuvre")
		.and_then(|title| title.text())
	{
		manga.title = title;
	}
	if let Some(cover) = html
		.select_first(".oe-affiche img")
		.and_then(|img| img.attr("abs:src"))
	{
		manga.cover = Some(cover);
	}
	manga.description = html
		.select_first("#synopsisText")
		.and_then(|synopsis| synopsis.text());
	manga.url = Some(series_url(&manga.key));

	let tags = html
		.select(".genre-pill")
		.map(|pills| pills.filter_map(|pill| pill.text()).collect::<Vec<_>>())
		.unwrap_or_default();

	// a series can have details for the anime, followed by the ones for the manga
	let mut format = String::new();
	if let Some(labels) = html.select("dl.oe-infos dt") {
		for label in labels {
			let Some(value) = label.next().and_then(|value| value.text()) else {
				continue;
			};
			match label.text().unwrap_or_default().as_str() {
				"Auteur" | "Auteurs" => {
					manga.authors = Some(value.split(',').map(|name| name.trim().into()).collect());
				}
				"Statut" => {
					manga.status = match value.as_str() {
						"En cours" => MangaStatus::Ongoing,
						"Terminé" => MangaStatus::Completed,
						"En pause" => MangaStatus::Hiatus,
						"Abandonné" | "Annulé" => MangaStatus::Cancelled,
						_ => MangaStatus::Unknown,
					}
				}
				"Format" => format = value,
				_ => {}
			}
		}
	}

	let is_webtoon = tags.iter().any(|tag| tag == "Webcomic")
		|| ["Webcomic", "Webtoon", "Manhwa", "Manhua"].contains(&format.as_str());
	manga.viewer = if is_webtoon {
		Viewer::Webtoon
	} else {
		Viewer::RightToLeft
	};
	manga.content_rating = if tags.iter().any(|tag| tag == "Ecchi" || tag == "Mature") {
		ContentRating::Suggestive
	} else {
		ContentRating::Safe
	};
	manga.tags = Some(tags);
}

impl Source for AnimeSama {
	fn new() -> Self {
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut params = catalogue_params(page);
		if let Some(query) = query {
			params.push("search", Some(&query));
		}
		for filter in filters {
			match filter {
				FilterValue::Sort { index, .. } => {
					if let Some(sort) = SORT_OPTIONS.get(index as usize) {
						params.push("tri", Some(sort));
					}
				}
				FilterValue::MultiSelect {
					id,
					included,
					excluded,
				} => {
					for value in included {
						params.push(&format!("{id}[]"), Some(&value));
					}
					for value in excluded {
						params.push(&format!("{id}_ex[]"), Some(&value));
					}
				}
				_ => {}
			}
		}
		get_catalogue(&params)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let html = get_html(&series_url(&manga.key))?;
		if needs_details {
			parse_details(&html, &mut manga);
			if needs_chapters {
				send_partial_result(&manga);
			}
		}
		if needs_chapters {
			manga.chapters = Some(chapters::get_chapters(&manga.key, &html)?);
		}
		Ok(manga)
	}

	fn get_page_list(&self, _manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let Some((work, folder)) = chapter.key.rsplit_once('/') else {
			bail!("Chapitre invalide");
		};
		let count = chapters::get_page_counts(work)?
			.get(folder)
			.copied()
			.unwrap_or_default();
		if count <= 0 {
			bail!("Ce chapitre n'est pas encore disponible sur Anime-Sama.");
		}
		let work = encode_uri_component(work);
		Ok((1..=count)
			.map(|page| Page {
				content: PageContent::url(format!(
					"{BASE_URL}/s2/scans/{work}/{folder}/{page}.jpg"
				)),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for AnimeSama {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		if listing.id == "latest" {
			return Ok(MangaPageResult {
				entries: parse_entries(&get_html(BASE_URL)?, "#containerAjoutsScans > .as-carte"),
				has_next_page: false,
			});
		}
		let mut params = catalogue_params(page);
		params.push("tri", Some(&listing.id));
		get_catalogue(&params)
	}
}

impl ImageRequestProvider for AnimeSama {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for AnimeSama {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(series_slug(&url).map(|slug| DeepLinkResult::Manga { key: slug.into() }))
	}
}

register_source!(
	AnimeSama,
	ListingProvider,
	ImageRequestProvider,
	DeepLinkHandler
);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku::alloc::vec;
	use aidoku_test::aidoku_test;

	fn update(key: &str) -> Manga {
		let manga = Manga {
			key: key.into(),
			..Default::default()
		};
		AnimeSama.get_manga_update(manga, true, true).unwrap()
	}

	fn listing(id: &str) -> MangaPageResult {
		let listing = Listing {
			id: id.into(),
			..Default::default()
		};
		AnimeSama.get_manga_list(listing, 1).unwrap()
	}

	#[aidoku_test]
	fn lists() {
		for id in ["latest", "note", "ajout"] {
			let result = listing(id);
			println!("{id}: {} {}", result.entries.len(), result.has_next_page);
			assert!(result.entries.len() > 10);
			assert!(result.entries.iter().all(|manga| manga.cover.is_some()));
			assert_eq!(result.has_next_page, id != "latest");
		}
	}

	#[aidoku_test]
	fn search_and_filters() {
		let result = AnimeSama
			.get_search_manga_list(Some("one piece".into()), 1, vec![])
			.unwrap();
		assert!(result.entries.iter().any(|manga| manga.key == "one-piece"));

		let genres = FilterValue::MultiSelect {
			id: "genre".into(),
			included: vec!["Action".into(), "Magie".into()],
			excluded: vec!["Isekai".into()],
		};
		let filtered = AnimeSama
			.get_search_manga_list(None, 1, vec![genres])
			.unwrap();
		println!("filtered: {}", filtered.entries.len());
		assert!(!filtered.entries.is_empty());
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let manga = update("one-piece");
		assert_eq!(manga.title, "One Piece");
		assert_eq!(manga.authors, Some(vec!["Eiichirou Oda".into()]));
		assert_eq!(manga.status, MangaStatus::Ongoing);
		assert_eq!(manga.viewer, Viewer::RightToLeft);
		assert!(manga.cover.is_some() && manga.description.is_some());
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), chapters[0]);
		assert!(chapters.len() > 1200);

		let pages = AnimeSama.get_page_list(manga, chapters[0].clone()).unwrap();
		let PageContent::Url(url, _) = &pages[0].content else {
			panic!("not a url");
		};
		let response = AnimeSama
			.get_image_request(url.clone(), None)
			.unwrap()
			.send()
			.unwrap();
		println!("{} pages, {url} {}", pages.len(), response.status_code());
		assert_eq!(response.status_code(), 200);
	}

	#[aidoku_test]
	fn special_chapters_and_spaces_in_title() {
		// the name of the folder ends with a space
		let manga = update("demonic-beast-hunter-survival-guide");
		assert_eq!(manga.viewer, Viewer::Webtoon);
		let chapters = manga.chapters.clone().unwrap();
		let first = chapters.last().unwrap().clone();
		assert_eq!(first.chapter_number, Some(0.0));
		assert!(!AnimeSama.get_page_list(manga, first).unwrap().is_empty());

		let chapters = update("four-knights-of-the-apocalypse").chapters.unwrap();
		let special = chapters
			.iter()
			.find(|chapter| chapter.chapter_number == Some(107.5))
			.unwrap();
		assert!(special.key.ends_with("/108"));
	}
}
