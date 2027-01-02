//! Frozen v1 catalog queries and entity representations.

use super::*;

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod tests;

pub(super) fn filter_reference(
    catalog: &Catalog,
    token: &str,
    kind: EntityKind,
) -> Result<Id, ApiError> {
    let requested = EntityRef::parse_token(token)
        .filter(|reference| reference.kind == kind && !reference.key.trim().is_empty())
        .ok_or_else(|| invalid_query(format!("filter must be a {} reference", kind.as_str())))?;
    requested.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no entity matches this reference in the current catalog",
        )
    })
}

pub(super) fn reference(catalog: &Catalog, kind: EntityKind, id: u32) -> Option<String> {
    EntityRef::of(catalog, kind, id).map(|reference| reference.to_token())
}

pub(super) fn release_year_key(
    release: &aede_core::model::Release,
    descending: bool,
) -> (bool, u32, String) {
    let year = release.year.unwrap_or_default();
    (
        release.year.is_none(),
        if descending { u32::MAX - year } else { year },
        text::normalize(&release.title),
    )
}

pub(super) fn release_item(
    catalog: &Catalog,
    release: &aede_core::model::Release,
) -> Option<ReleaseItem> {
    Some(ReleaseItem {
        reference: reference(catalog, EntityKind::Release, release.id)?,
        title: release.title.clone(),
        year: release.year,
        album_artist: release
            .album_artist_id
            .and_then(|id| reference(catalog, EntityKind::Artist, id)),
        track_count: release.track_ids.len(),
        cover_path: release.cover_path.clone(),
    })
}

pub(super) async fn status(State(state): State<ApiState>) -> Json<Status> {
    let mut capabilities = vec![
        "desktop_account_init_v1",
        "account_deletion_v1",
        "account_revocation_v1",
        "account_promotion_v1",
        "lyrics_timing_summary",
        "original_exports",
        "export_companions_v1",
        "export_track_visibility",
        "export_conversion_plans",
        "dynamic_browse_collections",
        "dynamic_browse_genres",
        "catalogue_album_genres_v1",
        "catalogue_track_genres_v1",
        "album_picker_sort_v1",
        "catalogue_browse_histogram_v1",
        "catalogue_added_order_v1",
        "grouped_album_browse_v1",
        "preferred_edition_covers_v1",
        "artist_artwork_import_v1",
        "disc_names_v1",
        #[cfg(feature = "experimental-ac3")]
        "film_chapters_v1",
        #[cfg(feature = "fetch")]
        "artwork_review_v1",
        "dynamic_browse_personal",
        "dynamic_browse_tags",
        "dynamic_browse_label",
        "dynamic_browse_tracks",
        "track_browse_histogram_v1",
        "biography_links_v1",
        "dynamic_browse_composers",
        "dynamic_browse_boxsets",
        "label_playback",
        "label_album_sort",
        "account_preferences",
        "radio_note_v1",
        "physical_collection_v1",
        "track_waveform",
        "dsd_original_playback",
        "integer_pcm_transport_v1",
        "pcm_f64_v1",
        "sacd_catalogue_tracks",
        "data_image_catalogue_tracks",
        "data_image_pcm_playback",
        "data_image_file_exports",
        "sacd_track_exports",
        "sacd_pcm_export_plans",
        "dsd_pcm_profiles",
        "alac_layout_assumption",
        "mood_rules",
        "mood_audio_features",
        "collection_rename",
        "collection_cover_actions_v1",
        "collection_identity",
        "collection_directory_v1",
        "collection_kind_filter_v1",
        "manual_collections_v1",
        "manual_collection_radios_v1",
        "collection_rule_edit_v1",
        "collection_freeze_count_v1",
        "query_editor_v1",
        "label_logos",
        "missing_label_logos_v1",
        "label_logo_discogs_page_v1",
        #[cfg(feature = "fetch")]
        "label_logo_discogs_image_v1",
        #[cfg(feature = "fetch")]
        "label_logo_discogs_token_v1",
        "missing_artist_artwork_v1",
        "missing_artist_artwork_v2",
        "album_track_pages",
        "artist_track_pages",
        "track_catalog_pages",
        "catalog_added_dates",
        "missing_studio_albums",
        "missing_decision_batch_v1",
        "label_biography",
        "analysis_coverage",
        "credit_audit_v1",
        "analysis_coverage_sort",
        "analysis_integrity",
        "advanced_search",
        "global_search_v1",
        "global_search_spelling_v1",
        "global_search_browse_v1",
        "member_participations",
        "music_search_v1",
        "music_relations_v1",
        "artist_full_relations_v1",
        "relation_annotations_v1",
        "relation_annotation_index_v1",
        "private_achievements",
        "album_listening",
        "album_listening_completed_v1",
        "home_statistics_v1",
        "home_statistics_v2",
        "listen_later_v1",
        "listen_later_label_v1",
        "listen_later_clear_v1",
        "external_listening_v1",
        "radio_history_v1",
        "podcast_history_v1",
        "video_history_v1",
        "video_history_metadata_v1",
        "album_track_visibility",
        "preferred_album_editions",
        "track_discovery",
        "artist_discovery",
        "personal_selection_sort_v1",
        "catalogue_reference_batches_v1",
        "catalogue_alphabet_v1",
        "album_disc_playback",
        "artist_discography_categories_v1",
        "artist_discography_edition_layout_v1",
        "album_track_visibility_query",
        "album_dsp_profiles",
        "native_album_normalization",
        "personal_reattachments_v1",
        "personal_reattachment_forget_v1",
        "personal_reattachment_forget_all_v1",
        "music_group_pages_v1",
        "spectrogram_preferences_v1",
        "queue_m3u",
        "grouped_m3u_exports",
        "library_m3u_files",
        "m3u_artwork_v1",
        "library_folders_v1",
        "library_track_location_v1",
        "artist_folder_images_v1",
        "library_folder_content_v1",
        "album_booklets",
        "album_videos_v1",
        "album_video_visibility_v1",
        "album_video_ranges_v1",
        "album_video_formats_v1",
        "eac_verification_v1",
        "m3u_playback_selection",
        "parental_controls",
        "album_m3u_lookup",
        "account_backup_v1",
    ];
    if cfg!(feature = "fetch") {
        capabilities.push("missing_album_covers");
    }
    if state.admin.is_some() {
        capabilities.push("fingerprint_job");
        capabilities.push("mood_audio_extraction");
        capabilities.push("library_m3u_publication");
        capabilities.push("library_m3u_scope");
        capabilities.push("m3u_track_visibility_override");
        capabilities.push("fetch_service_keys");
        capabilities.push("acoustid_user_key_v1");
        capabilities.push("administrative_tasks_list");
        capabilities.push("source_review");
        capabilities.push("source_review_acoustid");
        capabilities.push("library_tools_v1");
        capabilities.push("file_tags_review_v1");
        capabilities.push("file_tags_videos_v1");
        capabilities.push("file_tags_cache_v1");
        capabilities.push("file_tag_pictures_v1");
        if cfg!(feature = "fetch") {
            capabilities.push("file_tags_identify_v1");
            capabilities.push("acoustid_contribution_v1");
        }
        capabilities.push("library_integrity_v1");
        capabilities.push("library_maintenance_v1");
        capabilities.push("subsonic_keys_v1");
        capabilities.push("analysis_import_v1");
        capabilities.push("analysis_import_archive_v1");
        capabilities.push("analysis_import_status_v1");
        capabilities.push("track_analysis_v1");
        capabilities.push("network_audio_upnp");
        capabilities.push("network_audio_profiles");
        capabilities.push("network_audio_dsp_f64_v1");
        capabilities.push("network_audio_telemetry_v1");
        capabilities.push("library_generations");
        capabilities.push("generation_m3u_scope");
        capabilities.push("album_decode_test");
        capabilities.push("album_decode_results");
        capabilities.push("album_decode_progress");
        capabilities.push("album_decode_resume");
        if cfg!(feature = "fetch") {
            capabilities.push("fetch_discogs");
            capabilities.push("fetch_musicbrainz_first");
            capabilities.push("fetch_artist_summary_links");
            capabilities.push("fetch_track_lyrics");
            capabilities.push("lyrics_versions");
            capabilities.push("targeted_music_credits");
        }
    }
    let sqlite = state.sqlite_scan.read().await.is_some();
    let catalog_loaded = sqlite || state.catalog.read().await.is_some();
    let catalog_storage = if sqlite {
        "sqlite"
    } else if !catalog_loaded {
        "none"
    } else {
        "json"
    };
    Json(Status {
        versions: serde_json::json!({"aede":env!("CARGO_PKG_VERSION"),"flaccompagnon":aede_core::FLACCOMPAGNON_VERSION}),
        status: "ok",
        api_version: 1,
        catalog_loaded,
        catalog_storage,
        capabilities,
    })
}

pub(super) async fn library(State(state): State<ApiState>) -> Result<Json<Library>, ApiError> {
    let artwork_revision = state.artwork_revision.load(Ordering::Acquire).to_string();
    let sqlite = state.sqlite_scan.read().await.is_some();
    if sqlite && !crate::parental::supervised(&state) {
        return inspection::inspect(state, move |state| {
            // Keep the process marker and indexed snapshot in one publication.
            let _publication = state.catalog.blocking_read();
            let catalog_revision = state.parental.catalog_revision().to_string();
            runtime::sqlite_page(state, |reader| {
                let count = |kind| reader.count(kind).map_err(runtime::sqlite_read_failed);
                Ok(Library {
                    catalog_revision,
                    indexed_catalogue_revision: Some(reader.revision.to_string()),
                    artwork_revision,
                    scanned_at: reader.scanned_at,
                    files: count("file")?,
                    artists: count("artist")?,
                    releases: count("release")?,
                    recordings: count("recording")?,
                    tracks: count("track")?,
                })
            })?
            .ok_or_else(unavailable)
        })
        .await;
    }
    let guard = state.catalog.read().await;
    let catalog = guard.as_ref().ok_or_else(unavailable)?;
    Ok(Json(Library {
        catalog_revision: state.parental.catalog_revision().to_string(),
        indexed_catalogue_revision: None,
        artwork_revision,
        scanned_at: catalog.scanned_at,
        files: catalog.files.len(),
        artists: catalog.artists.len(),
        releases: catalog.releases.len(),
        recordings: catalog.recordings.len(),
        tracks: catalog.tracks.len(),
    }))
}

pub(super) async fn artists(
    State(state): State<ApiState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Page<ArtistItem>>, ApiError> {
    let options = list_query(query, ListKind::Artist)?;
    inspection::inspect(state, move |state| {
        let search = options.q.as_deref().and_then(text::SearchText::new);
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let mut rows: Vec<_> = catalog
            .artists
            .iter()
            .filter(|artist| {
                options
                    .mbid
                    .as_deref()
                    .is_none_or(|mbid| artist.mbid.as_deref() == Some(mbid))
                    && search.as_ref().is_none_or(|q| {
                        q.occurs_in(&artist.name)
                            || artist.aliases.iter().any(|alias| q.occurs_in(alias))
                    })
            })
            .collect();
        match options.sort {
            SortMode::Catalog if options.descending => rows.reverse(),
            SortMode::Name if options.descending => {
                rows.sort_by_cached_key(|artist| {
                    std::cmp::Reverse(text::normalize(&artist.sort_name))
                });
            }
            SortMode::Name => rows.sort_by_cached_key(|artist| text::normalize(&artist.sort_name)),
            _ => {}
        }
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(options.offset)
            .take(options.limit)
            .filter_map(|artist| {
                Some(ArtistItem {
                    reference: reference(catalog, EntityKind::Artist, artist.id)?,
                    name: artist.name.clone(),
                    sort_name: artist.sort_name.clone(),
                    mbid: artist.mbid.clone(),
                    aliases: artist.aliases.clone(),
                })
            })
            .collect();
        Ok(Page::new(
            items,
            total,
            options.offset,
            options.limit,
            catalog.scanned_at,
        ))
    })
    .await
}

pub(super) async fn releases(
    State(state): State<ApiState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Page<ReleaseItem>>, ApiError> {
    let options = list_query(query, ListKind::Release)?;
    inspection::inspect(state, move |state| {
        let search = options.q.as_deref().and_then(text::SearchText::new);
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let artist_id = options
            .artist
            .as_deref()
            .map(|token| filter_reference(catalog, token, EntityKind::Artist))
            .transpose()?;
        let mut rows: Vec<_> = catalog
            .releases
            .iter()
            .filter(|release| {
                options.year.is_none_or(|year| release.year == Some(year))
                    && artist_id.is_none_or(|id| release.album_artist_id == Some(id))
                    && search.as_ref().is_none_or(|q| q.occurs_in(&release.title))
            })
            .collect();
        match options.sort {
            SortMode::Catalog if options.descending => rows.reverse(),
            SortMode::Title if options.descending => {
                rows.sort_by_cached_key(|release| {
                    std::cmp::Reverse(text::normalize(&release.title))
                });
            }
            SortMode::Title => rows.sort_by_cached_key(|release| text::normalize(&release.title)),
            SortMode::Year => {
                rows.sort_by_cached_key(|release| release_year_key(release, options.descending))
            }
            _ => {}
        }
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(options.offset)
            .take(options.limit)
            .filter_map(|release| release_item(catalog, release))
            .collect();
        Ok(Page::new(
            items,
            total,
            options.offset,
            options.limit,
            catalog.scanned_at,
        ))
    })
    .await
}

pub(super) async fn tracks(
    State(state): State<ApiState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Page<TrackItem>>, ApiError> {
    let options = list_query(query, ListKind::Track)?;
    inspection::inspect(state, move |state| {
        let search = options.q.as_deref().and_then(text::SearchText::new);
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let release_id = options
            .release
            .as_deref()
            .map(|token| filter_reference(catalog, token, EntityKind::Release))
            .transpose()?;
        let mut rows: Vec<_> = catalog
            .tracks
            .iter()
            .filter(|track| {
                release_id.is_none_or(|id| track.release_id == Some(id))
                    && search.as_ref().is_none_or(|q| q.occurs_in(&track.title))
            })
            .collect();
        match options.sort {
            SortMode::Catalog if options.descending => rows.reverse(),
            SortMode::Title if options.descending => {
                rows.sort_by_cached_key(|track| std::cmp::Reverse(text::normalize(&track.title)));
            }
            SortMode::Title => rows.sort_by_cached_key(|track| text::normalize(&track.title)),
            _ => {}
        }
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(options.offset)
            .take(options.limit)
            .filter_map(|track| {
                Some(TrackItem {
                    reference: reference(catalog, EntityKind::Track, track.id)?,
                    title: track.title.clone(),
                    release: track
                        .release_id
                        .and_then(|id| reference(catalog, EntityKind::Release, id)),
                    recording: reference(catalog, EntityKind::Recording, track.recording_id),
                    duration_ms: track.duration_ms,
                })
            })
            .collect();
        Ok(Page::new(
            items,
            total,
            options.offset,
            options.limit,
            catalog.scanned_at,
        ))
    })
    .await
}

pub(super) async fn recordings(
    State(state): State<ApiState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<Page<RecordingItem>>, ApiError> {
    let options = list_query(query, ListKind::Recording)?;
    inspection::inspect(state, move |state| {
        let search = options.q.as_deref().and_then(text::SearchText::new);
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        let work_id = options
            .work
            .as_deref()
            .map(|token| filter_reference(catalog, token, EntityKind::Work))
            .transpose()?;
        let mut rows: Vec<_> = catalog
            .recordings
            .iter()
            .filter(|recording| {
                work_id.is_none_or(|id| recording.work_ids.contains(&id))
                    && search
                        .as_ref()
                        .is_none_or(|q| q.occurs_in(&recording.title))
            })
            .collect();
        match options.sort {
            SortMode::Catalog if options.descending => rows.reverse(),
            SortMode::Title if options.descending => rows.sort_by_cached_key(|recording| {
                std::cmp::Reverse(text::normalize(&recording.title))
            }),
            SortMode::Title => {
                rows.sort_by_cached_key(|recording| text::normalize(&recording.title))
            }
            _ => {}
        }
        let total = rows.len();
        let items = rows
            .into_iter()
            .skip(options.offset)
            .take(options.limit)
            .filter_map(|recording| {
                Some(RecordingItem {
                    reference: reference(catalog, EntityKind::Recording, recording.id)?,
                    title: recording.title.clone(),
                    mbid: recording.mbid.clone(),
                    track_count: recording.track_ids.len(),
                    work_count: recording.work_ids.len(),
                })
            })
            .collect();
        Ok(Page::new(
            items,
            total,
            options.offset,
            options.limit,
            catalog.scanned_at,
        ))
    })
    .await
}

pub(super) async fn entity(
    State(state): State<ApiState>,
    query: Result<Query<EntityQuery>, QueryRejection>,
) -> Result<Json<EntityDetail>, ApiError> {
    let Query(query) = query.map_err(|rejection| {
        error(
            StatusCode::BAD_REQUEST,
            "invalid_reference",
            rejection.body_text(),
        )
    })?;
    bounded_text(&query.reference, "ref", MAX_REFERENCE_BYTES)?;
    let requested = EntityRef::parse_token(&query.reference)
        .filter(|reference| !reference.key.trim().is_empty())
        .ok_or_else(|| {
            error(
                StatusCode::BAD_REQUEST,
                "invalid_reference",
                "ref must be a stable entity reference such as artist:miles davis",
            )
        })?;
    inspection::inspect(state, move |state| {
        let guard = state.catalog.blocking_read();
        let catalog = guard.as_ref().ok_or_else(unavailable)?;
        entity_detail(catalog, &requested, &state.lyrics_timing)
    })
    .await
}

pub(super) fn local_credits(
    catalog: &Catalog,
    kind: EntityKind,
    id: Id,
) -> Result<Vec<serde_json::Value>, ApiError> {
    catalog
        .credits
        .iter()
        .filter(|credit| credit.entity_kind == kind && credit.entity_id == id)
        .map(|credit| {
            let artist = catalog.artist(credit.artist_id).ok_or_else(unavailable)?;
            Ok(serde_json::json!({
                "reference": reference(catalog, EntityKind::Artist, artist.id),
                "name": artist.name,
                "role": credit.role,
                "credited_as": credit.credited_as,
                "attributes": credit.attributes.iter().map(|attribute| serde_json::json!({
                    "id": attribute.id,
                    "name": attribute.name,
                    "value": attribute.value,
                    "credited_as": attribute.credited_as,
                })).collect::<Vec<_>>(),
                "began": credit.began,
                "ended": credit.ended,
                "order": credit.order,
                "source": credit.source,
                "source_id": credit.source_id,
            }))
        })
        .collect::<Result<Vec<_>, ApiError>>()
}

pub(super) fn entity_detail(
    catalog: &Catalog,
    requested: &EntityRef,
    lyrics_timing: &aede_core::lyrics::TimingCache,
) -> Result<EntityDetail, ApiError> {
    let id = requested.resolve(catalog).ok_or_else(|| {
        error(
            StatusCode::NOT_FOUND,
            "entity_not_found",
            "no entity matches this reference in the current catalog",
        )
    })?;
    let detail = match requested.kind {
        EntityKind::Artist => {
            let artist = catalog.artist(id).ok_or_else(unavailable)?;
            EntityDetail::Artist {
                reference: requested.to_token(),
                name: artist.name.clone(),
                sort_name: artist.sort_name.clone(),
                mbid: artist.mbid.clone(),
                aliases: artist.aliases.clone(),
                releases: catalog
                    .releases_as_album_artist(id)
                    .into_iter()
                    .filter_map(|id| reference(catalog, EntityKind::Release, id))
                    .collect(),
            }
        }
        EntityKind::Release => {
            let release = catalog.release(id).ok_or_else(unavailable)?;
            EntityDetail::Release {
                reference: requested.to_token(),
                title: release.title.clone(),
                year: release.year,
                album_artist: release
                    .album_artist_id
                    .and_then(|id| reference(catalog, EntityKind::Artist, id)),
                tracks: release
                    .track_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Track, id))
                    .collect(),
                release_group: release
                    .release_group_id
                    .and_then(|id| reference(catalog, EntityKind::ReleaseGroup, id)),
                labels: release
                    .label_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Label, id))
                    .collect(),
                cover_path: release.cover_path.clone(),
                cover_available: crate::artwork::release_cover(catalog, release),
            }
        }
        EntityKind::Track => {
            let track = catalog.track(id).ok_or_else(unavailable)?;
            let file = catalog.file_of_track(track).ok_or_else(unavailable)?;
            let analyses = catalog
                .analyses_of(&file)
                .filter(|_| track.sacd.is_none() && track.image_member.is_none())
                .map(|record| {
                    let mut analysis = aede_core::store::analysis_to_json(record);
                    analysis.set(
                        "stale",
                        (!record.still_applies(file.size, file.mtime)).into(),
                    );
                    serde_json::from_str(&analysis.to_string_compact()).map_err(|_| {
                        error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "analysis_unavailable",
                            "stored analysis could not be serialized",
                        )
                    })
                })
                .collect::<Result<Vec<_>, ApiError>>()?;
            let (lyrics_available, lyrics_synced) =
                super::lyrics::presentation_state(catalog, track, &file, Some(lyrics_timing));
            EntityDetail::Track {
                reference: requested.to_token(),
                title: track.title.clone(),
                release: track
                    .release_id
                    .and_then(|id| reference(catalog, EntityKind::Release, id)),
                album_year: track
                    .release_id
                    .and_then(|id| catalog.release(id))
                    .and_then(|release| release.year),
                recording: reference(catalog, EntityKind::Recording, track.recording_id),
                duration_ms: track.duration_ms,
                disc_no: track.disc_no,
                track_no: track.track_no,
                properties: serde_json::json!({"codec":file.properties.codec,"container":file.properties.container,"sample_rate":file.properties.sample_rate,"bit_depth":file.properties.bit_depth,"channels":file.properties.channels,"bitrate_kbps":file.properties.bitrate_kbps,"lossless":file.properties.lossless,"dsd":aede_core::tags::dsd::capabilities(&file.properties)}),
                tags: file.tags.clone(),
                credits: local_credits(catalog, EntityKind::Track, id)?,
                path: file.path.clone(),
                image_member: track.image_member.clone(),
                size: catalog.image_entry(track).map_or(file.size, |e| e.size),
                analyses,
                lyrics_available,
                lyrics_synced,
                spectrum_available: track.sacd.is_none()
                    && track.image_member.is_none()
                    && aede_core::spectrum::picture_for(Path::new(&file.path)).is_file(),
            }
        }
        EntityKind::Recording => {
            let recording = catalog.recording(id).ok_or_else(unavailable)?;
            EntityDetail::Recording {
                reference: requested.to_token(),
                title: recording.title.clone(),
                isrc: recording.isrc.clone(),
                mbid: recording.mbid.clone(),
                tracks: recording
                    .track_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Track, id))
                    .collect(),
                works: recording
                    .work_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Work, id))
                    .collect(),
            }
        }
        EntityKind::Work => {
            let work = catalog.work(id).ok_or_else(unavailable)?;
            EntityDetail::Work {
                reference: requested.to_token(),
                title: work.title.clone(),
                mbid: work.mbid.clone(),
                recordings: work
                    .recording_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Recording, id))
                    .collect(),
            }
        }
        EntityKind::ReleaseGroup => {
            let group = catalog.release_group(id).ok_or_else(unavailable)?;
            EntityDetail::ReleaseGroup {
                reference: requested.to_token(),
                title: group.title.clone(),
                mbid: group.mbid.clone(),
                releases: group
                    .release_ids
                    .iter()
                    .filter_map(|&id| reference(catalog, EntityKind::Release, id))
                    .collect(),
            }
        }
        EntityKind::Label => {
            let label = catalog.label(id).ok_or_else(unavailable)?;
            EntityDetail::Label {
                reference: requested.to_token(),
                name: label.name.clone(),
                mbid: label.mbid.clone(),
                releases: catalog
                    .releases_of_label(id)
                    .into_iter()
                    .filter_map(|id| reference(catalog, EntityKind::Release, id))
                    .collect(),
            }
        }
        EntityKind::Genre => {
            let genre = catalog.genre(id).ok_or_else(unavailable)?;
            EntityDetail::Genre {
                reference: requested.to_token(),
                name: genre.name.clone(),
                releases: catalog
                    .releases_of_genre(id)
                    .into_iter()
                    .filter_map(|id| reference(catalog, EntityKind::Release, id))
                    .collect(),
                tracks: catalog
                    .tracks_of_genre(id)
                    .into_iter()
                    .filter_map(|id| reference(catalog, EntityKind::Track, id))
                    .collect(),
            }
        }
    };
    Ok(detail)
}
