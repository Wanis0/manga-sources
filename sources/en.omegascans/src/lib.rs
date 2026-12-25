#![no_std]
use aidoku::{
	Chapter, DeepLinkHandler, DeepLinkResult, FilterValue, ImageRequestProvider, Listing,
	ListingProvider, Manga, MangaPageResult, Page, PageContent, PageContext, Result, Source,
	alloc::{String, Vec, string::ToString},
	helpers::uri::QueryParameters,
	imports::net::{Request, TimeUnit, set_rate_limit},
	prelude::*,
};
use serde::de::DeserializeOwned;

mod models;

use models::{ChapterResponse, List, Series, SeriesChapter};

const BASE_URL: &str = "https://omegascans.org";
const API_URL: &str = "https://api.omegascans.org";

const SORT_OPTIONS: [&str; 4] = ["latest", "total_views", "created_at", "title"];

struct OmegaScans;

fn get_json<T: DeserializeOwned>(url: &str) -> Result<T> {
	Request::get(url)?
		.header("Accept", "application/json")
		.header("Referer", &format!("{BASE_URL}/"))
		.json_owned()
}

fn get_series_list(
	page: i32,
	query: &str,
	status: &str,
	order_by: &str,
	ascending: bool,
	tags: &[String],
) -> Result<MangaPageResult> {
	let mut params = QueryParameters::new();
	params.push("query_string", Some(query));
	params.push("status", Some(status));
	params.push("order", Some(if ascending { "asc" } else { "desc" }));
	params.push("orderBy", Some(order_by));
	// the website also has novels
	params.push("series_type", Some("Comic"));
	params.push("page", Some(&page.to_string()));
	params.push("perPage", Some("20"));
	params.push("tags_ids", Some(&format!("[{}]", tags.join(","))));
	params.push("adult", Some("true"));
	let result: List<Series> = get_json(&format!("{API_URL}/query?{params}"))?;
	Ok(MangaPageResult {
		entries: result.data.into_iter().map(Into::into).collect(),
		has_next_page: result.meta.current_page < result.meta.last_page,
	})
}

/// The slugs of the series and the chapter from a url, e.g. "/series/name/chapter-1".
fn slugs(url: &str) -> Option<(&str, Option<&str>)> {
	let path = url.split_once("/series/")?.1.split(['?', '#']).next()?;
	let mut slugs = path.split('/').filter(|slug| !slug.is_empty());
	Some((slugs.next()?, slugs.next()))
}

impl Source for OmegaScans {
	fn new() -> Self {
		set_rate_limit(3, 2, TimeUnit::Seconds);
		Self
	}

	fn get_search_manga_list(
		&self,
		query: Option<String>,
		page: i32,
		filters: Vec<FilterValue>,
	) -> Result<MangaPageResult> {
		let mut status = String::from("All");
		let mut order_by = SORT_OPTIONS[0];
		let mut is_ascending = false;
		let mut tags = Vec::new();
		for filter in filters {
			match filter {
				FilterValue::Select { value, .. } => status = value,
				FilterValue::Sort {
					index, ascending, ..
				} => {
					order_by = SORT_OPTIONS
						.get(index as usize)
						.copied()
						.unwrap_or(SORT_OPTIONS[0]);
					is_ascending = ascending;
				}
				FilterValue::MultiSelect { included, .. } => tags = included,
				_ => {}
			}
		}
		get_series_list(
			page,
			query.as_deref().unwrap_or(""),
			&status,
			order_by,
			is_ascending,
			&tags,
		)
	}

	fn get_manga_update(
		&self,
		mut manga: Manga,
		needs_details: bool,
		needs_chapters: bool,
	) -> Result<Manga> {
		let series: Series = get_json(&format!("{API_URL}/series/{}", manga.key))?;
		let series_id = series.id;
		if needs_details {
			// only listings have the type of a series, so keep the viewer from there
			let viewer = manga.viewer;
			manga.copy_from(series.into());
			if viewer != Default::default() {
				manga.viewer = viewer;
			}
		}
		if needs_chapters {
			let mut chapters: Vec<Chapter> = Vec::new();
			let mut page = 1;
			loop {
				let result: List<SeriesChapter> = get_json(&format!(
					"{API_URL}/chapter/query?page={page}&perPage=1000&series_id={series_id}"
				))?;
				chapters.extend(
					result
						.data
						.into_iter()
						.map(|chapter| chapter.into_chapter(&manga.key)),
				);
				if result.meta.current_page >= result.meta.last_page {
					break;
				}
				page += 1;
			}
			manga.chapters = Some(chapters);
		}
		Ok(manga)
	}

	fn get_page_list(&self, manga: Manga, chapter: Chapter) -> Result<Vec<Page>> {
		let response: ChapterResponse =
			get_json(&format!("{API_URL}/chapter/{}/{}", manga.key, chapter.key))?;
		let images = response.chapter.chapter_data.and_then(|data| data.images);
		if response.paywall && images.is_none() {
			bail!("This chapter has to be bought on the website, or isn't free yet.");
		}
		Ok(images
			.unwrap_or_default()
			.into_iter()
			.map(|url| Page {
				content: PageContent::url(if url.starts_with("http") {
					url
				} else {
					format!("{API_URL}/{url}")
				}),
				..Default::default()
			})
			.collect())
	}
}

impl ListingProvider for OmegaScans {
	fn get_manga_list(&self, listing: Listing, page: i32) -> Result<MangaPageResult> {
		get_series_list(page, "", "All", &listing.id, false, &[])
	}
}

impl ImageRequestProvider for OmegaScans {
	fn get_image_request(&self, url: String, _context: Option<PageContext>) -> Result<Request> {
		Ok(Request::get(url)?.header("Referer", &format!("{BASE_URL}/")))
	}
}

impl DeepLinkHandler for OmegaScans {
	fn handle_deep_link(&self, url: String) -> Result<Option<DeepLinkResult>> {
		Ok(
			slugs(&url).map(|(manga_key, chapter_key)| match chapter_key {
				Some(key) => DeepLinkResult::Chapter {
					manga_key: manga_key.into(),
					key: key.into(),
				},
				None => DeepLinkResult::Manga {
					key: manga_key.into(),
				},
			}),
		)
	}
}

register_source!(
	OmegaScans,
	ListingProvider,
	ImageRequestProvider,
	DeepLinkHandler
);

#[cfg(test)]
mod tests {
	use super::*;
	use aidoku::{ContentRating, MangaStatus, alloc::vec};
	use aidoku_test::aidoku_test;

	#[aidoku_test]
	fn lists_and_search() {
		for id in ["latest", "total_views"] {
			let listing = Listing {
				id: id.into(),
				..Default::default()
			};
			let result = OmegaScans.get_manga_list(listing, 1).unwrap();
			println!("{id}: {}", result.entries.len());
			assert!(result.entries.len() == 20 && result.has_next_page);
			assert!(result.entries.iter().all(|manga| manga.cover.is_some()));
		}
		let filters = vec![
			FilterValue::Select {
				id: "status".into(),
				value: "Completed".into(),
			},
			FilterValue::MultiSelect {
				id: "tags".into(),
				included: vec!["2".into()],
				excluded: vec![],
			},
		];
		let result = OmegaScans.get_search_manga_list(None, 1, filters).unwrap();
		println!("filtered: {}", result.entries.len());
		assert!(!result.entries.is_empty());
		assert!(
			result
				.entries
				.iter()
				.all(|manga| manga.status == MangaStatus::Completed)
		);
		// searching for a title that was just listed
		let title = result.entries[0].title.clone();
		let result = OmegaScans
			.get_search_manga_list(Some(title.clone()), 1, vec![])
			.unwrap();
		assert!(result.entries.iter().any(|manga| manga.title == title));
	}

	#[aidoku_test]
	fn details_chapters_and_pages() {
		let listing = Listing {
			id: "latest".into(),
			..Default::default()
		};
		let entry = OmegaScans
			.get_manga_list(listing, 1)
			.unwrap()
			.entries
			.remove(0);
		let manga = OmegaScans.get_manga_update(entry, true, true).unwrap();
		assert_eq!(manga.content_rating, ContentRating::NSFW);
		assert!(manga.description.is_some() && manga.tags.is_some());
		let chapters = manga.chapters.clone().unwrap();
		println!("{} chapters, first {:?}", chapters.len(), chapters[0]);
		assert!(
			chapters
				.iter()
				.all(|chapter| chapter.date_uploaded.is_some())
		);

		if let Some(locked) = chapters.iter().find(|chapter| chapter.locked) {
			assert!(
				OmegaScans
					.get_page_list(manga.clone(), locked.clone())
					.is_err()
			);
		}
		let free = chapters.iter().find(|chapter| !chapter.locked).unwrap();
		let pages = OmegaScans.get_page_list(manga, free.clone()).unwrap();
		let PageContent::Url(url, _) = &pages[0].content else {
			panic!("not a url");
		};
		let response = OmegaScans
			.get_image_request(url.clone(), None)
			.unwrap()
			.send()
			.unwrap();
		println!("{} pages, {}", pages.len(), response.status_code());
		assert_eq!(response.status_code(), 200);
	}
}
