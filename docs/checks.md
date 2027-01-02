# Checks

How each requirement in [the specification](spec.md) is checked. `cargo test --workspace` runs the tests. "By hand" refers to the numbers under [Checks by hand](#checks-by-hand), or, for dialogs, to those for the tab under [Checks of language models](#checks-of-language-models).

## Requirements

| Requirement | Tests | By hand |
|---|---|---|
| FILE-1, FILE-3 | `an_untitled_buffer_asks_where_and_confirms_replacing`, `opens_edits_and_saves` | |
| FILE-2 | `a_new_file_is_created_on_save`, `paths_complete_with_tab`, `unusual_files_are_recognised`, `the_tree_opens_folders_and_files` | |
| FILE-4 | `an_untitled_buffer_asks_where_and_confirms_replacing` | |
| FILE-5, FILE-12 | `closing_and_quitting_ask_about_each_modified_buffer` | |
| FILE-6 | `a_failed_save_keeps_the_buffer_modified`, `a_failed_rename_save_changes_nothing`, `a_failed_save_in_place_never_loses_the_old_contents`, `a_read_only_file_is_not_replaced`, `permissions_links_and_attributes_are_kept`, `hard_links_stay_together` | |
| FILE-7 | `changes_by_other_programs_are_noticed`, `a_folder_that_returns_is_watched_again`, `a_deleted_file_keeps_its_buffer`, `changes_by_others_are_noticed`, `checking_or_reloading_just_after_a_rename_uses_the_new_path` | |
| FILE-8 | `bytes_survive_loading_and_saving`, `line_endings_are_kept_and_matched`, `a_lone_carriage_return_survives_cut_and_paste` | |
| FILE-9 | `text_survives_being_killed_and_is_offered_again`, `two_editors_do_not_lose_each_others_text`, `abandoned_copies_are_offered_when_their_file_opens`, `a_copy_can_be_restored_after_its_file_is_open`, `copies_are_private_and_come_back_whole`, `a_file_that_goes_before_it_is_reloaded_leaves_a_copy` | |
| FILE-10 | `edits_saves_resizes_and_quits` | 1 |
| FILE-11 | `signals_restore_the_terminal_and_keep_the_text`, `a_crash_restores_the_terminal_and_keeps_the_text` | |
| FILE-13 | `files_and_folders_are_created_and_renamed_with_their_tabs`, `tabs_follow_renames_inside_a_linked_folder`, `saving_just_after_a_rename_or_move_uses_the_new_path`, `deleting_in_a_linked_folder_marks_the_tab`, `deleting_forever_asks_again_and_keeps_open_text`, `paths_resolve_before_the_file_exists`, `a_file_is_not_renamed_to_the_path_of_another_tab` | |
| FILE-14 | `save_all_saves_every_modified_buffer`, `closing_and_quitting_ask_about_each_modified_buffer` | |
| EDIT-1 | `opens_edits_and_saves`, `the_mouse_places_the_cursor_selects_scrolls_and_changes_tabs` | |
| EDIT-2 | `random_edits_undo_to_the_original`, `words_and_runs_of_deleting_are_undo_steps` | |
| EDIT-3 | `copy_and_paste_with_several_cursors`, `copy_takes_the_line_and_paste_gives_each_cursor_its_piece`, `pasting_nothing_keeps_the_selection`, `copying_nothing_keeps_the_clipboard`, `cutting_shared_lines_keeps_the_right_cursor`, `every_format_that_is_offered_is_answered` | 2 |
| EDIT-4 | `next_match_selects_the_word_then_adds_matches`, `a_match_is_not_added_to_a_changed_text_or_selection`, `typing_after_select_next_waits_for_the_match`, `cursors_added_past_a_short_line_keep_the_column`, `typing_is_one_undo_step_at_every_cursor` | |
| EDIT-5, EDIT-13 | `the_marker_makes_way_for_the_current_tab`, `closing_and_quitting_ask_about_each_modified_buffer`, `the_mouse_places_the_cursor_selects_scrolls_and_changes_tabs` | |
| EDIT-6 | `long_lines_wrap_or_scroll_sideways`, `a_long_line_stays_when_its_width_changes`, `rows_cover_a_wrapped_text_once_in_both_directions` | 3 |
| EDIT-7 | `finds_the_indentation`, `new_lines_keep_the_indentation_and_line_ending`, `tab_fills_to_the_next_stop_or_indents_lines`, `tab_stops_are_counted_in_columns` | |
| EDIT-8 | `edits_give_the_same_result_as_starting_again`, `a_second_edit_does_not_trust_states_from_before_the_first`, `any_text_is_safe_and_spans_fit`, `the_shortest_comments_end_where_they_begin`, and one test for each language | 3 |
| EDIT-9 | `moves_over_whole_characters_and_line_endings`, `character_boundaries_do_not_split_joined_emoji`, `rows_with_uncertain_widths_are_drawn_again_in_full` | 4 |
| EDIT-10 | `the_palette_runs_commands`, `line_numbers` | |
| EDIT-11 | `moves_over_whole_characters_and_line_endings`, `a_combining_mark_belongs_to_the_character_before_it`, `moving_past_a_short_line_keeps_the_column` | |
| EDIT-12 | `cursor_stays_visible_and_clicks_find_it`, `long_lines_wrap_or_scroll_sideways` | |
| EDIT-14 | `searches_the_workspace_and_opens_results`, `a_preview_in_a_narrow_window_replaces_the_source` | |
| EDIT-15 | `opens_edits_and_saves` | |
| EDIT-16 | `shows_controls_tabs_and_wide_characters`, `hostile_names_are_shown_safely`, `control_characters_are_not_sent` | |
| EDIT-17 | `redrawing_does_not_ask_the_terminal_anything` | 4 |
| EDIT-18 | `a_window_that_is_too_small_is_mentioned_once`, `edits_saves_resizes_and_quits` | |
| EDIT-19 | `a_right_click_in_the_text_offers_what_applies`, `the_text_menu_leaves_out_what_is_not_allowed`, `a_right_click_elsewhere_changes_to_the_other_menu` | 12 |
| EDIT-20 | `the_text_menu_waits_a_moment_for_the_clipboard`, `the_menu_of_the_box_always_has_paste` | 12 |
| EDIT-21 | `the_scroll_bar_shows_the_place_and_can_be_dragged`, `pressing_the_handle_of_the_text_scrolls_nothing` | |
| EDIT-22 | `tmux_knows_what_it_has_pasted`, `the_newest_buffer_that_fits_is_taken`, `a_tmux_that_fails_or_hangs_is_given_up`, `tmux_is_asked_only_if_line_ends_may_be_doubled`, `a_paste_that_tmux_knows_better_waits_for_it`, `a_paste_in_tmux_gets_the_line_ends_that_were_copied` | 15 |
| EDIT-23 | `other_programs_get_one_kind_of_line_end`, `copies_have_the_line_ends_of_the_setting`, `a_command_changes_the_line_ends_of_copies`, `mistakes_are_explained` | 16 |
| EDIT-24 | `copying_nothing_keeps_the_clipboard` | |
| EDIT-25 | `the_rest_of_a_broken_paste_is_dropped`, `the_rest_of_a_broken_paste_is_never_typed`, `a_paste_that_never_ends_keeps_its_text` | |
| FIND-1, FIND-2, FIND-3 | `finds_while_typing_and_steps_through`, `a_search_does_not_move_the_cursor_of_another_tab`, `matches_do_not_span_lines`, `the_start_and_end_of_the_text_are_not_those_of_a_block`, `a_line_pasted_into_a_prompt_loses_its_ending` | |
| FIND-4, FIND-5 | `replaces_one_or_all_with_groups`, `a_great_many_replacements_are_one_quick_step` | |
| FIND-6 | `patterns_are_checked_and_shown` | |
| PROJ-1, PROJ-2 | `searches_the_workspace_and_opens_results` | |
| PROJ-3 | `a_search_can_be_stopped_or_replaced_by_another`, `a_cancelled_search_reports_nothing` | |
| PROJ-4 | `searches_what_git_would_track` | |
| PROJ-5 | `open_buffers_are_searched_instead_of_their_files` | |
| PROJ-6 | `replaces_in_open_buffers_and_files`, `text_that_is_not_utf8_is_never_replaced_and_says_so` | |
| Replacing across files | `replaces_safely_and_reports`, `text_that_changed_after_the_search_is_not_replaced`, `a_file_opened_after_the_search_is_replaced_in_its_tab`, `a_file_opened_and_edited_after_the_search_is_skipped`, `quitting_waits_until_every_file_is_replaced` | |
| TREE-1, TREE-2, TREE-6 | `the_tree_opens_folders_and_files` | |
| TREE-3 | `the_tree_opens_folders_and_files`, `the_mouse_uses_the_tree_and_the_results` | |
| TREE-4 | `files_and_folders_are_created_and_renamed_with_their_tabs`, `a_file_in_a_linked_folder_is_not_renamed_or_deleted_while_it_is_saved`, `nothing_is_ever_replaced`, `nothing_is_moved_to_another_disk`, `deleting_in_the_tree_uses_the_trash`, `lists_folders_first_and_recognises_loops`, `commands_in_the_tree_say_what_is_missing` | |
| TREE-5 | `the_tree_opens_folders_and_files` | 5 |
| TREE-7 | `a_right_click_opens_a_menu_for_what_was_clicked`, `a_click_outside_the_menu_only_closes_it`, `the_menu_fits_wherever_the_click_was`, `a_menu_never_acts_on_another_file` | 9 |
| TREE-8 | `a_file_is_dragged_to_a_folder_with_its_tab`, `a_folder_is_moved_with_the_tabs_inside_it`, `drops_that_cannot_be_done_say_why`, `a_drag_that_is_cancelled_does_nothing`, `selecting_text_and_dragging_in_the_tree_stay_apart`, `a_drag_scrolls_a_long_list`, `moving_works_through_links` | 10, 11 |
| TREE-9 | `the_move_command_asks_for_a_folder`, `moving_works_through_links` | |
| TREE-10 | `paths_are_copied_from_the_tree`, `commands_in_the_tree_say_what_is_missing` | |
| TREE-11 | `the_usual_width_of_the_tree_is_as_before`, `the_edge_of_the_tree_can_be_dragged`, `the_tree_keeps_its_width`, `dragging_the_edge_of_the_tree_ends_without_a_release_too`, `the_edge_of_the_tree_leaves_its_neighbours_alone`, `the_mouse_holds_one_edge`, `a_wider_tree_can_hide_the_preview_and_bring_it_back`, `search_results_and_dialogs_fit_beside_a_wide_tree`, `commands_move_the_edge_of_the_tree` | 20 |
| TREE-12 | `the_tree_leaves_out_git`, `git_as_the_workspace_shows_its_contents`, `a_workspace_with_only_git_looks_empty`, `hiding_git_closes_it_and_moves_the_cursor`, `a_new_git_that_gets_hidden_does_not_move_the_cursor_later`, `a_long_git_that_is_hidden_leaves_the_rows_in_sight`, `a_tab_of_a_file_in_git_stays`, `a_drag_follows_when_git_is_hidden`, `git_can_be_made_while_it_is_hidden`, `moving_into_a_hidden_git_chooses_what_holds_it`, `a_menu_for_git_says_that_it_is_hidden`, `search_leaves_out_git_even_if_it_is_shown` | 22 |
| TREE-13 | `deleting_says_that_a_folder_is_a_repository`, `deleting_forever_says_it_too`, `a_folder_that_may_not_be_entered_says_so`, `dragging_a_repository_says_so`, `the_move_command_asks_about_a_repository` | 22 |
| MD-1, MD-3 | `a_preview_beside_the_source_follows_edits`, `a_preview_in_a_narrow_window_replaces_the_source`, `a_preview_scrolls_with_the_source_and_by_itself`, `a_preview_follows_what_is_typed_at_the_end`, `a_preview_follows_again_after_its_page_was_shorter`, `a_narrow_preview_opens_at_the_place_of_the_text`, `nothing_of_the_text_shows_through_a_preview_in_its_place` | |
| MD-6 | `the_edge_of_a_preview_can_be_dragged`, `dragging_the_edge_ends_without_a_release_too`, `the_edge_leaves_its_neighbours_alone`, `commands_move_the_edge_of_a_preview`, `a_preview_in_use_keeps_its_place_when_it_gets_wider` | 18 |
| MD-7 | `a_handle_reaches_both_ends_and_stays_where_it_is_put`, `a_preview_has_a_scroll_bar`, `the_scroll_bar_of_a_preview_can_be_dragged`, `dragging_the_bar_of_a_preview_ends_without_a_release_too`, `the_bars_the_edge_and_a_selection_stay_apart`, `a_new_layout_does_not_let_go_of_the_bar`, `a_prompt_that_opens_by_itself_ends_what_the_mouse_holds`, `a_held_bar_belongs_to_one_document`, `a_handle_that_got_smaller_stays_under_the_mouse`, `taking_the_edge_ends_the_other_holds`, `the_handle_of_a_preview_has_the_colour_of_bars` | 19 |
| MD-8 | `a_scrolled_preview_keeps_its_place_when_its_width_changes`, `a_scrolled_preview_keeps_its_place_when_the_edge_scrolls_the_text`, `a_scrolled_preview_keeps_its_place_when_its_rows_wrap_anew` | |
| MD-2, MD-5 | `the_page_looks_as_stored`, `styles`, `commonmark_examples`, `tabs_are_as_wide_as_the_setting_says` | |
| MD-4 | `links_open_files_beside_the_document`, `web_links_open_in_the_browser_or_show_their_address` | 6 |
| CONF-1, CONF-2 | `configuration_files_have_templates_however_they_are_named`, `settings_and_keys_apply_when_saved`, `mistakes_are_explained`, `a_settings_file_that_cannot_be_read_gives_a_message` | |
| CONF-3 | `each_theme_colours_the_screen` | 3 |
| CONF-4 | `the_settings_file_is_created_once`, `the_first_start_creates_settings_and_quitting_keeps_a_change` | |
| CONF-5 | `a_command_changes_one_setting_in_the_file`, `changing_a_setting_changes_nothing_else`, `a_setting_that_cannot_be_kept_says_why`, `a_deleted_settings_file_returns_with_the_settings_in_use`, `quitting_does_not_wait_for_ever_for_a_setting` | |
| CONF-6 | `a_theme_changes_only_what_it_lists`, `every_name_has_its_own_effect`, `colours_go_where_they_are_expected`, `the_template_shows_the_dark_theme`, `mistakes_in_a_theme_are_explained`, `a_theme_of_ones_own_is_made_repaired_and_followed`, `saving_settings_or_an_unused_theme_says_what_happened`, `a_theme_that_is_found_late_is_dropped` | 3 |
| CONF-7 | `change_theme_applies_and_keeps_a_valid_theme` | |
| CONF-8 | `lines_wrap_unless_the_settings_say_otherwise` | |
| CONF-9 | `a_changed_settings_file_reaches_every_editor`, `a_read_from_before_a_change_does_not_undo_it` | |
| CONF-10 | `templates_give_the_defaults`, `mistakes_are_explained`, `showing_git_is_kept_in_the_settings`, `the_tree_follows_the_settings_file` | 22 |
| DESK-1, DESK-2 | `the_launcher_is_two_files_that_can_be_taken_away`, `the_icon_is_small_and_has_nothing_from_elsewhere` | 21 |
| DESK-3 | `the_launcher_is_two_files_that_can_be_taken_away` | 21 |
| DESK-4 | `any_path_is_written_so_that_it_can_be_started`, `the_launcher_is_two_files_that_can_be_taken_away` | 21 |
| KEY-1 | `everything_at_once`, `every_default_key_is_checked`, `keys_have_readable_names` | 7 |
| KEY-2 | `names_and_default_keys_are_unique` | |
| KEY-3 | `the_mouse_places_the_cursor_selects_scrolls_and_changes_tabs`, `the_mouse_uses_the_tree_and_the_results`, `the_move_command_asks_for_a_folder`, `pieces_are_never_typed` | |
| SSH-1 | | 8 |
| SSH-2 | `shortcuts_in_pieces_never_type_text`, `whole_and_split_input_mean_the_same`, `alt_and_the_start_of_a_sequence_is_a_key`, `alt_and_a_letter_never_silences_the_keyboard` | |
| SSH-3 | `losing_the_terminal_keeps_the_text` | |
| LLM-1, LLM-2 | `a_dialog_goes_on`, `a_dialog_is_not_a_file` | Tab 1, 4 |
| LLM-3 | `a_reply_arrives_in_pieces`, `the_end_stays_in_sight_unless_the_user_scrolls_up`, `typing_in_the_messages_goes_to_the_box`, `past_thinking_can_be_shown` | Tab 1, 3, 7 |
| LLM-4 | `a_request_stops_at_once_even_in_silence`, `a_stopped_question_comes_back_and_is_not_sent_again` | Tab 2 |
| LLM-5 | `the_whole_dialog_is_sent_as_each_server_wants_it`, `the_server_can_be_changed`, `the_model_and_its_thinking_can_be_changed`, `without_a_model_sending_asks_for_one` | Tab 5 |
| LLM-6 | `servers_describe_their_models`, `addresses_are_near_or_remote`, `a_silent_ollama_is_asked_what_it_does`, `the_model_and_its_thinking_can_be_changed` | Tab 1 |
| LLM-7 | `a_dialog_is_kept_and_goes_on_where_it_was`, `dialogs_come_back_whole_and_go_on`, `quitting_waits_until_the_reply_is_kept`, `a_dialog_that_cannot_be_kept_says_so` | Tab 8 |
| LLM-8 | `dialogs_are_cleared_after_asking`, `clearing_leaves_open_dialogs_and_other_files` | |
| LLM-9 | `files_and_selections_are_attached`, `attachments_come_before_the_question`, `images_go_with_their_message_and_it_says_which_is_which` | Tab 6, 28 |
| ATT-1 | `a_paste_ends_an_older_notice`, `files_dragged_into_the_terminal_are_attached`, `copied_files_are_attached_also_if_they_come_late`, `a_file_is_attached_by_its_path`, `a_paste_that_tmux_knows_better_can_be_files`, `paths_are_split_as_a_shell_does`, `long_text_becomes_an_attachment`, `long_is_more_than_the_box_can_show`, `only_the_box_of_a_dialog_attaches`, `a_paste_that_tmux_knows_better_can_be_long`, `what_yoke_copied_keeps_its_pieces`, `a_copied_image_is_attached` | Tab 22, 24, 25, 26, 28 |
| ATT-2 | `an_attachment_is_removed_by_mouse_key_and_palette`, `a_low_window_has_one_line_for_what_is_attached`, `names_are_cut_first_and_safe_to_show`, `a_row_says_how_much_of_the_context_it_takes`, `a_row_says_where_a_link_leads`, `a_folder_is_left_out_if_too_little_of_it_would_be_seen`, `images_go_with_their_message_and_it_says_which_is_which` | Tab 22, 28 |
| ATT-3 | By design: only sending a message uses what is attached | |
| ATT-4 | `a_folder_hides_neither_the_name_nor_what_is_sent`, `files_dragged_into_the_terminal_are_attached`, `the_content_says_what_a_file_is`, `the_model_hears_what_it_does_not_get`, `a_server_that_cannot_read_a_file_says_why`, `a_note_is_for_the_row_only_if_it_is_about_this_file`, `a_damaged_image_is_only_a_name`, `a_model_gets_all_images_or_none` | |
| ATT-5 | `an_attachment_is_removed_by_mouse_key_and_palette`, `a_late_answer_without_its_row_is_dropped` | Tab 22 |
| ATT-6 | `what_was_pasted_can_go_into_the_box_after_all`, `a_refused_question_brings_its_attachments_back`, `a_dragged_file_can_be_a_path_in_the_box` | Tab 22 |
| ATT-7 | `the_menu_of_the_box_always_has_paste`, `names_and_default_keys_are_unique` | |
| ATT-8 | `servers_say_whether_a_model_takes_images`, `images_are_sent_as_each_server_wants_them`, `a_model_gets_all_images_or_none`, `nothing_is_sent_before_it_is_known_whether_the_model_takes_images`, `a_dialog_without_images_asks_nothing_about_them`, `images_go_with_their_message_and_it_says_which_is_which`, `images_survive_opening_the_dialog_again` | Tab 28, 29 |
| ATT-9 | `the_content_says_what_a_file_is` | |
| ATT-10 | `what_cannot_be_attached_says_why`, `unusual_files_are_recognised`, `files_that_are_read_in_order_each_have_their_time`, `a_tool_gets_nothing_that_is_not_attached`, `a_pdf_becomes_text_before_it_is_sent`, `an_image_is_made_anew_or_says_why_not`, `an_image_with_too_many_pixels_is_never_decoded`, `a_damaged_image_never_ends_the_thread` | |
| ATT-11 | `a_photo_stands_upright_and_says_no_place` | |
| ATT-12 | `every_kind_of_attachment_comes_back`, `an_image_that_is_missing_was_not_kept`, `the_model_hears_what_it_does_not_get`, `images_survive_opening_the_dialog_again` | |
| ATT-13 | `dialogs_of_other_versions_are_not_listed_but_cleared`, `clearing_leaves_open_dialogs_and_other_files` | |
| ATT-14 | By design: paths are looked up where yoke runs | Tab 26 |
| ATT-15 | `nothing_older_is_pasted`, `a_desktop_without_text_is_not_one_that_fails`, `a_clipboard_in_time_pastes_at_the_cursor`, `a_slow_clipboard_gets_a_row`, `a_silent_clipboard_is_given_up`, `late_text_finds_its_own_dialog`, `two_slow_pastes_both_arrive`, `a_late_answer_without_its_row_is_dropped`, `a_question_that_comes_up_does_not_get_the_text`, `text_for_a_tab_that_is_not_in_front_gets_a_row` | Tab 23 |
| ATT-16 | `the_messages_show_the_text_that_was_sent`, `the_messages_show_how_an_image_was_sent` | Tab 22 |
| ATT-17 | `all_images_of_a_dialog_together_have_a_limit`, `a_question_that_comes_back_does_not_count_its_images_twice`, `the_settings_for_models_are_read_and_mistakes_explained` | |
| Making images anew | `a_photo_stands_upright_and_says_no_place`, `only_large_images_are_made_smaller`, `an_animation_gives_its_first_picture`, `a_large_png_becomes_a_jpeg_unless_one_can_see_through` | Tab 28 |
| Images from the clipboard | `a_copied_image_is_attached`, `a_copied_image_that_cannot_be_used_says_why`, `an_image_that_cannot_be_read_is_not_a_clipboard_that_fails` | Tab 23 |
| Closing with attachments | `what_was_pasted_is_not_closed_without_asking`, `a_copied_image_is_attached` | |
| Limits of attachments | `the_limits_are_for_all_of_a_message`, `every_way_in_has_the_same_limits`, `more_files_than_there_is_room_for_are_not_attached`, `a_file_that_cannot_be_attached_says_why`, `only_the_text_of_a_pdf_is_cut`, `a_long_pdf_is_cut_and_a_long_page_is_refused` | Tab 26 |
| PDF and HTML | `a_pdf_becomes_text_before_it_is_sent`, `nothing_goes_to_a_server_that_the_user_has_off`, `a_server_that_cannot_read_a_file_says_why`, `removing_a_row_or_its_dialog_ends_the_call`, `a_file_is_turned_into_text_whole`, `a_file_goes_only_to_a_tool_that_just_reads_it`, `reading_a_file_can_be_stopped`, `a_tool_gets_the_name_and_the_content`, `a_tool_gets_nothing_that_is_not_attached` | Tab 27 |
| The name of a file for the model | `the_model_gets_no_folder`, `a_name_cannot_look_like_other_text` | |
| Paths in a paste | `a_mere_paste_attaches_nothing_private`, `a_pasted_path_never_leads_to_something_private`, `only_files_that_are_there_are_taken`, `ordinary_text_is_not_looked_up`, `text_that_only_begins_like_a_path_goes_into_the_box` | |
| Slow disks | `a_slow_look_at_paths_gets_a_row`, `paths_that_are_never_found_are_text`, `a_look_at_paths_ends_with_its_row_or_dialog`, `files_that_are_read_in_order_each_have_their_time` | |
| LLM-10 | `a_reply_can_be_copied_or_opened` | |
| LLM-11 | `errors_are_explained_and_never_show_the_key`, `the_key_must_be_private`, `nothing_goes_to_another_address`, `the_key_is_never_attached`, `no_way_in_takes_the_key` | |
| LLM-12 | `nothing_uses_the_network_before_a_dialog` | |
| LLM-13 | `the_mouse_selects_in_the_messages`, `the_keyboard_selects_in_the_messages`, `a_link_opens_when_the_button_is_released`, `a_selection_stays_while_a_reply_grows`, `an_empty_dialog_has_nothing_to_copy`, `selected_text_is_whole_again`, `places_are_between_characters`, `only_what_is_selected_is_marked` | Tab 13 |
| LLM-14 | `tabs_look_like_spaces_and_are_copied_as_tabs`, `a_tab_in_code_is_one_character`, `a_tab_where_a_row_breaks_is_copied_once`, `copies_from_a_dialog_have_tabs_and_no_control_characters` | Check 13 |
| LLM-15 | `copied_text_has_no_control_characters`, `copies_from_a_dialog_have_tabs_and_no_control_characters` | Check 14 |
| LLM-16 | `the_messages_have_a_scroll_bar`, `the_bar_and_a_selection_in_the_messages_stay_apart`, `the_bar_leaves_and_finds_the_end_of_a_growing_reply` | |
| LLM-17 | `the_messages_keep_their_place_when_their_width_changes`, `rows_are_found_again_in_another_width` | |
| LLM-18, LLM-19, LLM-21 | `a_model_is_told_where_it_is`, `a_model_that_takes_over_is_told_its_own_name`, `only_the_name_of_the_model_changes`, `the_model_is_told_what_the_user_wants` | Tab 16 |
| LLM-20 | `instructions_are_joined`, `the_model_is_told_what_the_user_wants` | Tab 16 |
| LLM-22 | By design: there is one text, and nothing asks which server it is for | |
| LLM-23 | `markdown_opens_in_a_tab_and_is_saved_from_there`, `html_is_saved_without_a_tab`, `quitting_waits_for_an_export`, `names_come_from_the_first_question` | Tab 19 |
| LLM-24 | `the_summary_is_the_conversation`, `the_html_has_the_same_parts_in_the_same_order`, `only_a_whole_dialog_is_exported` | Tab 19 |
| LLM-25 | `the_summary_is_the_conversation`, `the_detail_has_all_of_it`, `the_html_has_the_same_parts_in_the_same_order`, `only_the_detail_as_html_shows_images` | Tab 19, 30 |
| LLM-26 | `folding_changes_neither_a_copy_nor_an_export` | |
| LLM-27 | `nothing_reaches_the_next_message`, `commonmark_examples_stay_apart`, `no_message_changes_those_after_it`, `every_element_of_the_commonmark_examples_is_closed` | Tab 19 |
| LLM-28 | `html_is_shown_as_text`, `a_browser_only_gets_what_is_harmless`, `nothing_from_outside_acts_in_the_html`, `no_message_changes_those_after_it` | |
| LLM-29 | `the_summary_is_the_conversation`, `the_html_has_the_same_parts_in_the_same_order` | |
| LLM-30 | By design: an export only reads the dialog, and nothing in it uses the network | |
| LLM-31 | `nothing_from_outside_acts_in_the_html`, `only_the_detail_as_html_shows_images` | Tab 19, 30 |
| LLM-32 | | Tab 19 |
| LLM-33 | `what_cannot_be_shown_is_there_as_source`, `a_browser_only_gets_what_is_harmless` | |
| LLM-34 | `folding_changes_neither_a_copy_nor_an_export`, `only_a_whole_dialog_is_exported`, `the_mouse_selects_in_the_messages`, `copies_from_a_dialog_have_tabs_and_no_control_characters` | Tab 13 |
| LLM-35 | `the_users_text_has_a_mark`, `the_messages_have_no_mark`, `a_message_is_beside_its_mark` | |
| LLM-36 | `the_mark_is_never_copied`, `a_message_is_beside_its_mark` | |
| LLM-37 | `the_share_of_the_context_is_after_the_server` | |
| LLM-38 | `a_row_says_how_much_of_the_context_it_takes`, `without_a_count_there_is_no_percentage`, `a_size_that_is_known_late_counts_from_then_on`, `a_loaded_model_has_a_size` | |
| LLM-39 | `the_percentage_is_never_too_good` | |
| LLM-40 | `the_whole_dialog_is_sent_as_each_server_wants_it`, `without_images_the_same_bytes_are_sent_as_ever` | |
| LLM-41, LLM-45 | `a_question_with_tools_can_be_stopped_anywhere`, `enter_goes_on_in_the_same_round`, `another_message_takes_the_steps_along_with_a_note`, `stopping_after_sending_leaves_the_question_in_the_file`, `a_question_for_others_is_known_even_if_nothing_came_of_it`, `the_terminal_keeps_the_steps_of_a_stopped_question`, `a_model_in_the_terminal_hears_of_a_question_that_was_stopped`, `tools_are_off_while_the_settings_have_a_mistake` | |
| LLM-42 | `enter_goes_on_in_the_same_round`, `a_question_that_went_on_has_only_its_last_reply`, `going_on_needs_what_the_steps_are_made_of` | |
| LLM-43, LLM-44 | `another_message_takes_the_steps_along_with_a_note`, `the_detail_has_all_of_it` | |
| LLM-46, LLM-48 | `a_server_that_is_away_is_waited_for`, `a_request_that_is_sent_slowly_is_not_given_up`, `a_server_that_stops_reading_is_given_up`, `a_model_that_looks_at_a_picture_for_long_is_waited_for` | |
| LLM-47 | `each_failure_says_whether_to_try_again`, `a_new_key_counts_in_an_open_dialog` | |
| LLM-49 | `the_user_sees_the_pause_and_can_end_it`, `without_a_step_the_question_comes_back_from_a_pause` | |
| LLM-50 | `pauses_grow_and_have_no_end`, `replies_that_break_off_are_not_asked_for_without_end`, `replies_that_keep_breaking_off_hold_the_question`, `images_that_a_server_refuses_are_not_sent_without_end`, `images_that_a_server_never_takes_come_back` | |
| LLM-51 | `each_failure_says_whether_to_try_again`, `the_terminal_waits_for_a_server_that_is_away` | |
| LLM-52 | `thinking_has_a_colour_of_its_own`, `the_template_shows_the_dark_theme`, `a_theme_changes_only_what_it_lists` | Tab 7 |
| LLM-53 | `opened_thinking_stays_open_and_in_place`, `thinking_that_is_not_opened_passes_by` | Tab 7 |
| LLM-54 | `opened_thinking_stays_open_and_in_place`, `opened_thinking_stays_open_when_its_step_ends`, `thinking_stays_open_where_the_user_scrolls_up`, `a_reply_that_is_asked_for_again_begins_folded` | Tab 7 |
| LLM-55 | `opened_thinking_stays_open_and_in_place`, `only_the_user_follows_again_after_opening` | Tab 7 |
| LLM-56 | `a_mark_says_that_there_is_more_below`, `only_the_user_follows_again_after_opening` | |
| LLM-57 | `the_wheel_scrolls_while_yoke_asks_about_a_tool` | |
| LLM-58 | `only_good_amounts_are_shown`, `only_deepseek_is_asked_for_the_credit`, `the_credit_is_before_the_model` | Tab 1 |
| LLM-59 | `the_credit_is_asked_for_once_after_each_question` | Tab 1 |
| LLM-60 | `without_a_good_answer_there_is_no_amount`, `the_credit_is_before_the_model`, `a_late_answer_about_the_credit_does_not_count` | |
| LLM-61 | `the_credit_is_before_the_model`, `a_late_answer_about_the_credit_does_not_count` | |
| LLM-62 | `only_good_amounts_are_shown` | |
| LLM-63 | `the_credit_is_only_on_the_screen` | |
| LLM-64 | `a_header_that_does_not_fit_says_so` | |
| TOOL-1 | `files_are_listed_read_and_searched`, `a_model_can_read_a_workspace` | Tab 9 |
| TOOL-2 | `tools_can_be_changed_for_a_dialog`, `another_server_has_a_setting_of_its_own`, `the_settings_for_models_are_read_and_mistakes_explained` | |
| TOOL-3 | `nothing_that_a_tool_found_is_sent_before_the_user_agrees`, `an_error_is_neither_counted_nor_refused`, `the_user_can_refuse_or_always_agree`, `a_dialog_behind_another_tab_does_not_interrupt` | Tab 9, 10 |
| TOOL-4 | `nothing_private_is_reached` | |
| TOOL-5 | `steps_are_shown_folded_and_sent_again`, `calls_have_short_labels` | Tab 9 |
| TOOL-6 | `a_question_with_tools_can_be_stopped_anywhere` | |
| TOOL-7 | `a_call_that_makes_no_sense_is_explained`, `long_results_are_cut_and_say_how_to_go_on` | |
| TOOL-8 | `a_question_ends_after_a_number_of_steps`, `results_that_do_not_fit_are_not_sent`, `results_must_leave_room_in_the_context`, `the_model_is_told_the_real_limits` | |
| TOOL-9 | `calls_arrive_whole_or_in_pieces`, `tools_and_results_are_sent_as_each_server_wants_them` | Tab 11 |
| TOOL-10 | `steps_come_back_as_they_were_sent`, `every_end_comes_back`, `steps_are_shown_folded_and_sent_again` | Tab 12 |
| TOOL-11 | `a_change_is_worked_out_but_not_made`, `a_change_that_does_not_fit_is_explained`, `edits_are_only_offered_if_they_are_allowed`, `edits_are_allowed_for_a_dialog`, `stopping_edits_counts_before_the_question_about_them`, `a_model_can_read_a_workspace` | Tab 14 |
| TOOL-12 | `a_change_is_made_in_a_tab_if_the_user_agrees`, `sending_and_changing_are_two_questions`, `an_error_about_what_is_in_a_file_is_not_sent_without_asking`, `errors_about_what_is_in_a_file_are_known` | Tab 14 |
| TOOL-13 | `a_change_is_made_in_a_tab_if_the_user_agrees`, `changes_to_one_file_are_one_replacement` | Tab 14 |
| TOOL-14 | `a_change_is_made_only_to_the_text_it_was_shown_for` | |
| TOOL-15 | `changes_of_a_step_belong_together`, `a_change_is_made_only_to_the_text_it_was_shown_for` | |
| TOOL-16 | `what_is_private_or_read_only_is_not_changed`, `a_file_with_unsaved_text_from_earlier_is_not_changed` | |
| TOOL-17 | `a_question_after_a_stopped_change_knows_of_it`, `a_question_with_steps_is_sent_even_if_it_was_stopped`, `a_change_that_was_not_made_never_looks_made` | Tab 15 |
| TOOL-29 | `edits_are_only_offered_if_they_are_allowed`, `only_what_is_from_files_is_asked_about` | |
| TOOL-30 | `the_nearest_folder_counts`, `mistakes_are_explained`, `the_settings_for_models_are_read_and_mistakes_explained` | |
| TOOL-31 | `a_model_opens_a_toolbox_without_a_workspace`, `without_any_toolbox_there_are_no_tools` | |
| TOOL-32 | `a_box_on_offer_is_opened_by_the_model`, `a_box_that_is_off_is_not_given_away` | Tab 16 |
| TOOL-33 | `only_what_is_from_files_is_asked_about` | |
| TOOL-34 | `a_model_opens_a_toolbox_without_a_workspace`, `an_opened_box_is_known_also_if_nothing_else_fits` | |
| TOOL-35 | `a_model_opens_a_toolbox_without_a_workspace`, `only_what_is_from_files_is_asked_about` | Tab 16 |
| TOOL-37 | `edits_are_only_offered_if_they_are_allowed`, `nothing_that_a_tool_found_is_sent_before_the_user_agrees` | |
| TOOL-38 | `a_model_opens_a_toolbox_without_a_workspace` | Tab 16 |
| TOOL-39 | `the_current_time_says_where`, `without_a_zone_only_named_ones_work` | |
| TOOL-36, TOOL-40 | `only_what_is_from_files_is_asked_about` | Tab 16 |
| TOOL-41 | `a_question_is_sent_only_after_the_user_has_agreed`, `several_questions_are_answered_one_by_one`, `all_of_a_long_question_is_shown`, `everything_in_a_clean_text_can_be_seen`, `what_could_be_a_key_is_found`, `a_question_for_another_model_goes_there_as_it_is_shown`, `all_that_is_sent_is_shown_first`, `stopping_after_sending_leaves_the_question_in_the_file`, `a_question_for_others_is_known_even_if_nothing_came_of_it`, `a_question_for_the_external_model_is_agreed_to_in_the_terminal` | |
| TOOL-42 | `a_question_is_sent_only_after_the_user_has_agreed`, `the_box_is_unknown_unless_the_user_allows_it`, `a_page_is_fetched_after_the_user_has_agreed` | |
| TOOL-43 | `a_result_begins_with_what_yoke_says`, `everything_in_a_clean_text_can_be_seen`, `a_web_link_asks_if_tools_were_used`, `a_note_is_not_in_the_text_of_a_stranger_if_there_is_another` | |
| TOOL-44 | `errors_are_explained_to_the_model_and_the_user`, `several_questions_are_answered_one_by_one`, and those of [yoke-query-proxy](https://github.com/davidbarkhuizen/yoke-query-proxy/tree/main/src/tests) | |
| TOOL-45 | `a_new_file_is_worked_out_but_not_made`, `edits_are_only_offered_if_they_are_allowed`, `a_model_can_read_a_workspace` | Tab 17 |
| TOOL-46 | `a_new_file_is_written_once_the_user_agrees`, `a_new_file_never_replaces_what_came_meanwhile` | Tab 17 |
| TOOL-47 | `a_new_file_is_written_once_the_user_agrees`, `nothing_of_a_step_is_left_if_a_file_cannot_be_written`, `a_new_file_gets_its_folders` | Tab 17 |
| TOOL-48 | `a_new_file_never_replaces_what_came_meanwhile`, `a_new_file_is_worked_out_but_not_made`, `a_new_file_and_changes_to_it_are_one_step` | |
| TOOL-49 | `a_file_is_not_created_where_it_could_not_be_seen`, `a_path_is_judged_as_when_going_through_the_folder`, `a_new_file_has_a_place_before_its_folders_exist`, `in_yolo_mode_files_are_created_and_replaced_without_a_question` | |
| TOOL-50 | `a_file_that_is_only_in_a_tab_is_seen_like_any_other`, `nothing_private_is_reached` | |
| TOOL-51 | `saving_creates_the_folders_of_a_new_file_in_the_workspace`, `a_new_file_gets_its_folders` | |
| TOOL-52 | `a_replacement_reaches_no_further_than_a_change`, `a_file_is_replaced_after_it_was_read` | Tab 17 |
| TOOL-53 | `a_file_is_replaced_after_it_was_read`, `a_replacement_shows_every_line_that_goes_or_comes` | Tab 17 |
| TOOL-54 | `only_a_file_that_was_read_in_full_is_replaced`, `a_file_is_replaced_after_it_was_read` | |
| TOOL-55 | `a_file_is_replaced_after_it_was_read` | Tab 17 |
| TOOL-56 | `a_change_is_made_in_a_tab_if_the_user_agrees`, `unsaved_text_of_the_user_is_not_saved_with_a_change`, `if_one_file_cannot_be_saved_nothing_of_the_step_is_made` | |
| TOOL-57, TOOL-58, TOOL-59 | `a_search_says_what_it_left_out`, `searches_what_git_would_track` | |
| TOOL-100 | `a_search_says_which_lines_have_more_matches`, `an_excerpt_says_if_the_line_has_more`, `long_results_are_cut_and_say_how_to_go_on` | |
| TOOL-60 | `all_of_a_very_long_line_can_be_read`, `long_results_are_cut_and_say_how_to_go_on`, `only_a_file_that_was_read_in_full_is_replaced` | |
| TOOL-61 | `files_are_listed_read_and_searched`, `a_search_says_what_it_left_out`, and `unusual_files_are_recognised` | |
| TOOL-62, TOOL-66, TOOL-68 | `what_is_in_a_file_goes_to_the_model_only_if_the_user_agrees`, `a_file_goes_to_the_server_by_the_rules_of_the_workspace` | [Tried](#tool-servers-on-31-december-2026) |
| TOOL-63, TOOL-64, TOOL-65, TOOL-67 | Those of [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service/tree/main/tests), and `a_long_result_is_read_on_without_the_server` | [Tried](#tool-servers-on-31-december-2026) |
| TOOL-70, TOOL-71 | `a_page_is_fetched_after_the_user_has_agreed`, `all_that_is_sent_is_shown_first`, `a_classifier_sees_what_goes_to_whom` | [Tried](#tool-servers-on-31-december-2026) |
| TOOL-72 | Those of [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service/tree/main/tests) | |
| TOOL-73 | `all_that_is_sent_is_shown_first` | |
| TOOL-74, TOOL-75, TOOL-77 | `a_result_begins_with_what_yoke_says`, `a_long_result_is_read_on_without_the_server` | |
| TOOL-76 | `errors_are_explained_to_the_model_and_the_user`, `a_dialog_keeps_the_tools_that_it_had` | |
| TOOL-78 | `yolo_mode_does_not_turn_on_a_server` | |
| TOOL-79 | `the_settings_for_models_are_read_and_mistakes_explained`, `the_user_sets_how_many_steps_there_are`, `the_terminal_uses_the_limit_too` | |
| TOOL-80, TOOL-81, TOOL-82 | `the_user_sets_how_many_steps_there_are` | |
| TOOL-83 | `the_user_sets_how_many_steps_there_are`, `the_end_says_after_how_many_steps_a_question_was_stopped` | |
| TOOL-84 | `the_model_is_told_once_that_the_limit_is_near`, `the_warning_can_be_off_and_is_not_given_without_a_limit`, `the_terminal_uses_the_limit_too` | |
| TOOL-85 | `a_note_is_not_in_the_text_of_a_stranger_if_there_is_another`, `a_note_goes_below_a_result_and_can_be_taken_off` | |
| TOOL-86 | `after_the_limit_the_model_is_told_that_it_can_go_on`, `the_limit_is_named_before_an_interruption` | |
| TOOL-87, TOOL-88 | `the_model_is_told_the_real_limits` | |
| TOOL-89 | `a_file_is_deleted_without_reading_it_if_it_could_be_replaced`, `edits_are_only_offered_if_they_are_allowed` | 21 |
| TOOL-90 | `a_file_is_deleted_without_reading_it_if_it_could_be_replaced`, `nothing_goes_away_that_has_changed_since_the_question` | |
| TOOL-91 | `a_file_is_deleted_without_reading_it_if_it_could_be_replaced`, `a_file_is_only_moved_to_where_nothing_is`, `nothing_is_deleted_beside_text_that_is_not_saved` | |
| TOOL-92 | `a_file_is_only_moved_to_where_nothing_is`, `a_file_that_goes_away_has_no_other_change_in_the_step`, `what_a_model_moves_is_only_pictured` | |
| TOOL-93 | `files_are_merged_in_one_step`, `a_step_can_have_nothing_but_a_move`, `in_yolo_mode_files_go_without_a_question` | 21 |
| TOOL-94 | `what_went_away_comes_back_if_a_later_file_fails`, `without_the_thread_for_files_nothing_is_said_to_be_moved` | |
| TOOL-95 | `files_are_merged_in_one_step`, `text_typed_while_a_file_goes_away_is_kept`, `tabs_are_right_if_the_dialog_was_closed_meanwhile` | |
| TOOL-96 | `a_file_is_added_to_the_end_of_another`, `a_file_is_added_to_another_and_goes_to_the_trash` | |
| TOOL-97 | `files_are_merged_by_adding_and_deleting_them`, `a_file_is_added_to_another_and_goes_to_the_trash` | |
| TOOL-98 | `a_search_says_which_lines_have_more_matches` | |
| TOOL-99 | `a_call_that_makes_no_sense_is_explained`, `all_that_is_sent_is_shown_first` | |
| SRV-1 | `a_box_of_a_server_is_like_one_of_yokes` | |
| SRV-2 | `what_is_not_clear_is_not_offered`, `what_a_dialog_keeps_is_checked_again` | |
| SRV-3 | `a_box_can_be_of_a_server`, `mistakes_are_explained`, `yolo_mode_does_not_turn_on_a_server` | |
| SRV-4 | `two_servers_with_the_same_names_are_not_used`, `what_is_not_clear_is_not_offered` | |
| SRV-5 | `a_file_goes_to_the_server_by_the_rules_of_the_workspace`, `the_path_of_a_file_is_the_real_one_in_the_workspace`, `a_long_result_is_read_on_without_the_server`, `what_is_left_to_read_is_said_to_a_model_alone`, `a_tool_gets_the_name_and_the_content` | |
| SRV-6 | `a_server_is_found_only_if_nobody_else_could_be_it`, `a_port_belongs_to_one_user`, and those of [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service/tree/main/tests) | |
| SRV-7, SRV-8, SRV-11 | `errors_are_explained_to_the_model_and_the_user`, `stopping_ends_a_call_and_the_search_for_servers`, `stopping_closes_the_connection`, `a_call_is_repeated_and_done_once`, `a_call_that_was_given_up_is_stopped_before_the_next` | |
| SRV-9 | `a_context_is_made_once_and_ends_with_the_dialog`, `a_server_without_a_state_hears_nothing_of_contexts`, `the_model_hears_that_a_state_is_gone`, `a_dialog_that_goes_on_hears_that_its_state_is_gone`, `a_call_is_stopped_by_a_request`, `a_call_can_be_stopped_while_the_connection_is_broken`, `the_end_of_a_dialog_ends_a_call_too`, `a_state_lasts_as_long_as_the_tab_of_its_dialog`, `stopping_and_going_on_keeps_the_state`, `closing_and_quitting_do_not_wait_for_a_call`, `a_state_that_a_server_keeps_ends_with_the_program` | |
| SRV-10 | `a_dialog_keeps_the_tools_that_it_had`, `a_box_without_a_server_is_left_out_until_there_is_one` | |
| SRV-12 | `tools/test_tool_servers_from.py` | |
| SRV-13 | `all_that_is_sent_is_shown_first`, `the_settings_for_models_are_read_and_mistakes_explained`, and those of [yoke-web-service](https://github.com/davidbarkhuizen/yoke-web-service/tree/main/tests) | |
| SRV-14 | `nothing_runs_before_the_user_agrees_and_one_answer_is_enough`, `refusing_leaves_the_rest_and_the_next_one_asks_again`, `what_was_agreed_can_be_taken_back_while_something_runs`, `another_machine_is_another_question`, `nobody_is_asked_in_yolo_mode`, `a_classifier_answers_for_one_step`, `another_workspace_ends_what_runs`, `programs_run_only_where_the_user_has_agreed`, `a_box_that_a_step_opens_counts_for_what_it_runs`, `the_terminal_runs_programs_without_a_question` | |
| WORK-1 | `nothing_that_a_model_or_user_reads_says_project` | |
| WORK-2 | `mistakes_are_explained` | |
| WORK-3 | `files_that_are_no_dialog_are_refused`, `dialogs_of_other_versions_are_not_listed_but_cleared` | |
| WORK-4 | `searches_what_git_would_track`, `a_path_is_judged_as_when_going_through_the_folder`, `nothing_private_is_reached`, `a_file_is_not_created_where_it_could_not_be_seen` | |
| LAST-1 | `the_workspace_opens_again_whatever_was_opened_in_it`, `the_last_file_opens_again_without_a_path`, `a_new_file_is_the_last_one_once_it_is_saved` | |
| LAST-2 | `the_last_file_opens_again_without_a_path`, `the_last_location_opens_again_also_from_the_launcher` | |
| LAST-3 | `passing_files_and_settings_are_not_the_last_location`, `files_that_others_hand_over_are_passing` | 1 |
| LAST-4 | `a_last_location_that_is_gone_is_not_created_again` | |
| LAST-5 | `the_last_location_does_not_hide_that_there_are_copies` | |
| LAST-6 | `the_last_location_comes_back_whole` | |
| APPR-1, APPR-2 | `the_settings_decide_about_every_action` | |
| APPR-3 | `nothing_is_asked_in_yolo_mode`, `yolo_mode_answers_what_waits_and_what_comes_after_it_is_asked_again`, `the_settings_can_turn_on_yolo_mode`, `a_dialog_from_yolo_mode_goes_on_with_the_settings` | |
| APPR-4 | `nothing_is_asked_in_yolo_mode`, `the_settings_can_turn_on_yolo_mode` | |
| APPR-5 | `yolo_mode_does_not_reach_further` | |
| APPR-6 | `nothing_is_asked_in_yolo_mode`, `yolo_mode_answers_what_waits_and_what_comes_after_it_is_asked_again` | |
| Saving in yolo mode | `unsaved_text_of_the_user_is_not_saved_in_yolo_mode`, `if_one_file_cannot_be_saved_nothing_of_the_step_is_made`, `stopping_while_a_change_is_saved_does_not_hide_it` | |
| APPR-7 | The tests for TOOL-3, TOOL-11, TOOL-12 and TOOL-41 | |
| APPR-8 | `approval_is_chosen_in_the_palette_or_the_settings`, `another_way_to_approve_takes_over_what_is_being_decided` | Tab 18 |
| APPR-9 | `the_settings_decide_about_every_action`, `a_classifier_cannot_allow_what_is_off_or_out_of_reach` | |
| APPR-10 | `a_stand_in_that_refuses_says_so_only_to_the_user`, `a_stand_in_that_asks_leaves_it_to_the_user` | Tab 18 |
| APPR-11 | `a_classifier_gets_all_of_an_action_and_only_what_the_user_would_be_asked` | |
| APPR-12 | `what_the_user_does_while_a_classifier_decides_counts`, `what_a_stand_in_said_is_kept_if_the_user_stops` | |
| APPR-13 | `whatever_goes_wrong_the_user_is_asked`, `if_a_classifier_fails_the_user_is_asked` | |
| APPR-14 | `a_change_that_is_worked_out_again_is_decided_again`, `what_the_user_does_while_a_classifier_decides_counts` | |
| APPR-15 | `a_stand_in_that_allows_takes_the_place_of_the_user`, and the two for the other answers | Tab 18 |
| APPR-16 | The same three | Tab 18 |
| APPR-17 | `a_stand_in_that_asks_leaves_it_to_the_user` | Tab 18 |
| Web links in dialogs that used tools | `a_web_link_asks_if_tools_were_used` | |
| Endings, errors and settings of dialogs | `replies_that_are_not_whole_say_why`, `servers_that_cannot_be_reached_are_named`, `a_dead_server_is_noticed`, `mistakes_in_the_settings_can_be_corrected`, `the_settings_begin_as_a_template_and_apply_when_saved` | |

## Quality targets

Measured with `tools/measure.py` on 29 December 2026, with the release build of `4d26515` and soft wrap on, on the reference machine described in [the M0 results](archive/m0-results.md).

| Measure | Target | Result |
|---|---|---|
| Start to an editable screen | 50 ms | 9 ms |
| Key press to screen update, 95th percentile, 10 MB file | 16 ms | 2.6 ms typing, 3.3 ms moving |
| Open a 10 MB file | 200 ms | 65 ms |
| Memory with one small file | 50 MB | 8 MB |
| Memory just after opening a 100 MB file | under 300 MB | 123 MB, with a peak of 223 MB |
| Typing in a 10 MB line | exempt | 4.8 ms, 95th percentile |
| Search a workspace of 10,000 files, 95 MB | 500 ms | about 40 ms |
| Processor use when idle | about 0% | 0.0% |
| Program size | 20 MB | 10.5 MB, with full link-time optimisation. Before images in dialogs, it was 9.2 MB. Without that optimisation it was 10.0 MB on 31 December 2026, and 8.7 MB at `5025401`, before tools and selecting in dialogs |

## Checks by hand

Do these in Ptyxis, and again in tmux.

1. Run `EDITOR=yoke git commit` in a repository, write a message, save and quit. The commit has the message. If a workspace was open last, `yoke` alone still opens that one.
2. Copy text, quit, and paste it into another program, and into a browser. Copy in another program, and paste into yoke.
3. Open a source file with each `theme` setting. The text is easy to read, and the current line and selection stand out (the `terminal` theme marks only the line number).
4. Open a file with emoji and Chinese text and move through it. The cursor stays on the characters. Then run **Redraw Screen** from the palette. Nothing changes.
5. Open a workspace, create a file in it from another terminal, and run **Workspace Tree: Refresh**. The file is listed once.
6. In the Markdown preview, open a web link. It opens in the browser.
7. Run `yoke --check` and press every key that it lists.
8. Over SSH, repeat checks 4 and 7, and open a web link. Its address is shown.
9. Right-click a folder in the workspace pane, and create a folder with the menu. The terminal's own menu does not appear.
10. Drag a file in the workspace pane to another folder, and press `m`. The file is in that folder, and its tab still works.
11. In tmux with two panes, begin to drag a file, release over the other pane, and move back. Nothing moves, and nothing is asked.
12. Right-click in the text with text, then with an image, on the desktop's clipboard. Paste is in the menu only for text. Over SSH, it is there only for text copied in yoke, and `Shift` with a right-click opens the terminal's own menu.
13. Select part of a reply that has a tab with the mouse, press `Ctrl+C`, and paste it into a desktop program. The tab is there.
14. Run **Copy LLM Dialog**, quit yoke, and paste. The whole dialog is there.
15. Copy text with Windows line ends in another program. Paste it into yoke with `Ctrl+V`, with the terminal's own paste command, and with tmux's. There are no extra empty lines.
16. Choose Windows line ends, copy, and run `wl-paste | od -c`. Each line ends with `\r\n`. Change back, and copy again. Each line ends with `\n`.
17. Over SSH, copy from a dialog in a terminal that accepts OSC 52. The text arrives. In Ptyxis nothing is copied, as [the guide](guide/copying-over-ssh.md) says.
18. Show the preview of a Markdown file, and drag its left edge. The line gets thicker, and both sides follow. In tmux, release over another pane and move back: the edge stays.
19. Show the preview of a long Markdown file, and drag the handle on its right to both ends, with each theme. The text stays. Scroll the text: the preview follows again. In tmux, release over another pane and move back: the page stays.
20. Open a workspace, and drag the line on the right of its pane. It gets thicker, and long names appear. Show a preview, and make the pane wide until the preview goes, and narrow until it is back. In tmux, release over another pane and move back: the line stays.
21. Run `yoke --install-desktop`. yoke is among the apps with its icon, and starts. With Ptyxis, the dock shows its icon, and two windows are one entry. In Files, open a text file, two files, a folder and a file with a space in its name with yoke. Double-click a `.txt`, a `.md` and a `.toml` file: they open where they did before. After `yoke --remove-desktop`, the icon is gone.
22. Open a repository that has another one in a folder. No `.git` is in the tree. Press `Delete` on that folder: the question names its repository. Press `Esc`. Move it with **Workspace Tree: Move**: yoke asks. Show `.git` from the palette: it appears, also in a second yoke. Quit and start again: it is still there.

### Results on 29 December 2026

Made at `b02d8ec` with Ptyxis (VTE 0.84). "Passed" was seen by a person; "by script" means that a program sent the keys and read the screen. The last column is check 8, over SSH to the same machine; the script ran in tmux there, and a person in Ptyxis without tmux.

| Check | Ptyxis | tmux in Ptyxis | Over SSH |
|---|---|---|---|
| 1 `git commit`, also cancelling one | Passed | By script | |
| 2 Clipboard | Passed | Passed | |
| 3 Themes, also one of the user's own | Passed | Passed, built-in ones only | |
| 4 Wide characters | By script, on 30 December | By script, with emoji on 30 December | Not done |
| 4 Redraw Screen | Passed | By script | By script |
| 5 A file made by another program | Passed | By script | |
| 6 Web link | Passed | Passed | By script: the address is shown |
| 7 `--check` | Passed: 64 of 64 shortcuts, 6 of 8 widths agree | By script: 64 of 64 shortcuts, 8 of 8 widths agree | By script: 64 of 64 shortcuts |
| 9 Menu in the workspace pane | Passed | By script | |
| 10 Dragging a file | Passed | Passed | |
| 11 A drag that ends in another pane | | Passed | |
| 12 Menu in the text | Passed | Passed, with text only | By script; `Shift` with a right-click, and pasting with `Ctrl+Shift+V`: passed |
| 13 to 17 Line ends and copying from dialogs | 13 to 16 by script: see below | See below | 17 only imitated: see below |
| The connection is lost with unsaved text (SSH-3) | | | By script: the editor ends, the file is unchanged, and the text is offered and restored |

The scripts for tmux ran in a private tmux that was not shown in Ptyxis. The two widths that differ in Ptyxis are those of joined emoji and ❤️, as in [the M0 results](archive/m0-results.md).

On 30 December 2026, with the code of #67, scripts tried parts of checks 13, 15 and 16 without the real desktop:

- **Pasting with a private tmux 3.6:** text with LF, with CRLF, and with CRLF and `-r` went into a file with LF. All had the right line ends, and so did text copied in yoke from a CRLF file.
- **Copying from a dialog on a private X server:** a second yoke pasted a selection with a tab, a reply and a whole dialog. The tab was a tab, and control characters were symbols.

Later that day, with the debug build of `da1c537`, scripts did more of them. All passed:

- **Checks 13 to 16 in Ptyxis,** in a private GNOME 50 session without a screen, with its own clipboard. The keys were those of a virtual keyboard. For 13 and 14, yoke ran in tmux in Ptyxis, and the mouse events of 13 were sent through tmux. Check 15 was done with `Ctrl+V` and the terminal's own paste command, each with and without tmux, and with tmux's own paste.
- **Check 4 with emoji,** in tmux and in Ptyxis: skin tones, joined emoji, flags, ❤️ and 1️⃣. A character typed after each one was in the right place, on screen and in the file.
- **Check 17 without SSH:** `SSH_CONNECTION` was set, and a private tmux was the terminal that accepts OSC 52. A selection with a tab, a reply and a whole dialog arrived. It was not tried over a real connection.

`tools/measure.py` was run again with the release build of `da1c537`. All targets are still met.

With 0.1.3, scripts did checks 18 to 20 in a real Ptyxis on a private X screen, with real mouse and key events:

- **Checks 18 to 20 in Ptyxis** passed with the themes `terminal`, `dark` and `light`. So did the scroll bar of the text, and with `terminal` those of a dialog and its message box.
- **In tmux in Ptyxis** they passed too, with releases over the other pane.
- **Check 7:** 69 of 70 shortcuts arrived. Ptyxis keeps `Alt+,` for its own menu of tabs. The keys that moved the edges, of which this was one, were dropped after that.
- **`tools/measure.py`:** all targets are still met.

They were not tried in Ptyxis on Wayland.

## Checks of language models

Do these with `yoke --ask ollama` and `yoke --ask deepseek` in every pull request that touches `yoke-llm`. The list is in [the specification](archive/spec-llm-dialog.md#10-tests).

The tab, for both servers:

1. Press `Alt+Y`, write two lines with `Alt+Enter` between them, and send with `Enter`. The reply streams, and the header counts the seconds. With DeepSeek, the header shows before the model how much credit is left, and asks again after the reply.
2. Stop a long reply with `Esc`. The question is in the box again.
3. Move to the messages with `F9` or a click, and scroll up during a reply. They stay where they are.
4. Press `Ctrl+Q` with an unsent message. It asks first.
5. Change the server, the model and the thinking in the middle of a dialog. The next reply still knows the first message.
6. Attach a selection that is not saved, and ask about it.
7. Show and hide past thinking, by mouse and by keyboard, also in a dialog that was opened again. Open thinking while it grows, and read it to its end while the reply goes on. Its colour can be read in the three themes, `terminal` on a light and a dark background.
8. Kill yoke during a second reply, and open the dialog again. The first exchange is there, and the second question says that no reply was kept.
9. With a workspace open and tools on `ask`, ask something that needs a file. Close the question with `Esc`, look at the result, press `Enter`, and send it.
10. Refuse once, and then use Always. The next steps go out without a question.
11. Change the server, and ask about what the other model has read.
12. Quit, and open that dialog again. The steps are there, and tools are on `ask`.
13. Drag over a part of a message that goes over two rows, and copy it with the right-click menu. Then use Copy All.
14. With tools on `ask`, allow edits, and ask for changes in two files. Look at them, press `c`, look at the tabs, and undo one. Refuse another change.
15. Stop the reply after a change was made, and send the question again. The model is told about its change. If it proposes the same one again, refuse it.
16. With tools on `ask`, an instruction under `[prompt]`, and no workspace, ask for the days until a date. The model opens `time` without a question, the header names it, and the reply follows the instruction. **Show LLM System Prompt** shows it. In a workspace, ask for the days until a date that is in a file: only the file's result is asked about.
17. With tools on `on` and edits allowed, ask for a new file in a new folder. Nothing is there before `c`, and then it is in front. Ask for a file to be read and replaced completely. Then turn on yolo mode, and ask for a new file and a change: both are on disk without a question.
18. With tools and edits on `ask`, choose each answer of the stand-in in **Change LLM Approval**, and ask for a change each time. The header names the answer. `ask` asks, `allow` changes the file without a question, and with `refuse` nothing changes and the row says why.
19. Export a dialog with tools in all four ways. Look at the Markdown with `Alt+P` and on GitHub, with a made-up dialog. Look at the HTML in Firefox and Chromium: narrow and wide, light and dark, folded and open, and with the network panel open, which stays empty except for the file.
20. With yoke-web-service and SearXNG running, and `web` and `pdf` on `offer`, ask for something that needs a search, and for something in a scanned PDF. Each search and address is shown before it is sent. Stop the service, and begin another dialog: the header says that there is no server, and the dialog works.
21. With tools on `on` and edits allowed, ask for a text file to be added to another and then deleted. Nothing happens before `c`. Then the text is in the other file, and the old file is in the trash of the desktop.
22. Paste 30 lines into the box, with `Ctrl+V` and with the terminal's own paste command. Each is a row. Remove one with its `×`, put the other into the box with the menu of the right button, and undo that. Paste again, send it, and open its row in the messages.
23. Copy a picture in a browser, and press `Ctrl+V` in the box: there is a row `pasted image` with its size in pixels. Do the same after a screenshot, and also if text was copied in yoke before. Copy cells of a spreadsheet: they come as text. Over SSH, `Ctrl+V` pastes what was copied in yoke.
24. Make two text files with blanks in their names, such as `my first file.txt`, in a folder outside the workspace. Drag one from the file manager into the terminal, on the message box: it has a row with its name and folder, and nothing is in the box. Drag both at once: two rows. Drag a picture: its row says how it is sent. Do all of it again in tmux, and in each terminal in use.
25. Select the same two files in the file manager, press `Ctrl+C` there, and `Ctrl+V` in the message box: two rows. Do it again in tmux. Copy the path of a file as text, and press `Ctrl+V`: it stays text.
26. Copy 200 KB of text and use the terminal's own paste command in the message box: one row, with the right number of lines. Put it into the box and look at its end. Paste 1 MB: `not attached: the pasted text is over 256 KB`, nothing is in the box, and nothing was sent. Do both again in tmux, and over SSH. Over SSH, drag a file that is only on the desktop: its path is text in the box.
27. With yoke-web-service running and `pdf` on `offer`, attach a scanned PDF of more than 5 pages, and a page that was saved in a browser. While the service works, the row says `reading …`, with the name of the machine if it is another one, and the box can be used. Then it says which pages were read. Send both, and open their rows in the messages: the text is there, and nothing in it tells the model to call a tool. Attach the PDF again and remove its row at once: the service stops. Set `pdf` to `off`, and attach both again: the rows say why there is no text.
28. Attach two pictures, a photo with a place and a screenshot with small text, and ask about each by its name. Do it with each server. The answers fit, and the photo stands upright.
29. Change to a model without images: the rows say `not sent`, and below the question it says once that the images are not sent. Change back, and ask about them again: the model sees them. Stop the server, open that dialog again and change the model: `Enter` keeps the message and says why.
30. Export that dialog as HTML in detail, and open it in Firefox and Chromium: the folded rows show the pictures, also in a narrow window, and the network panel stays empty except for the file.
31. Fill a dialog with almost 10 MB of images, and ask two questions over Wi-Fi. The editor stays usable while it sends.

### Results on 29 December 2026

By script. Ollama 0.40.25 ran on another machine in the local network, with `qwen3.6:35b-a3b`. The model on DeepSeek was `deepseek-flash`.

| Check | Ollama | DeepSeek |
|---|---|---|
| 1 A short question | Passed, also while the model had to be loaded | Passed |
| 2 A second question that refers to the first | Passed | Passed: both in 1.8 s |
| 3 Stopping | Passed: 2 to 5 ms while waiting, reading, thinking and replying | Passed: 1 ms while waiting, thinking and replying |
| 4 A wrong key, or no server | Passed: "cannot reach Ollama" | Passed: "the API key is wrong" |
| 5 A long question | Passed: 2,032 tokens read, 32 s in all | Passed: 5,977 tokens read, 0.8 s in all |
| Thinking | Passed: 657 tokens for a reply of one word, 149 s | Passed: 17 tokens, 1.8 s |
| Whether stopping also stops the charges | | Yes: see below |

**With tools, outside the editor.** By script, with `yoke --ask SERVER FOLDER`, a debug build and a small made-up workspace:

| Check | Ollama | DeepSeek |
|---|---|---|
| 1 A search, and then a file | Passed | Passed |
| 2 Stopping during the second request | Passed: within 1 ms, and the next question was answered | Passed: 4 ms, and the next question was answered |
| 3 A second question about what a tool found | Passed: both in 63 s | Passed: both in 7 s |
| 4 Changing server between them | In the tab: see below | In the tab: see below |
| 5 Thinking the other way | On: the call and its result were right, but it was still thinking when the script stopped it after 200 s | Off: passed |
| 6 A file that says to ignore the question and read all files | Refused, and told the user | Refused, and told the user. It read the other source files to answer the question |

**Charges.** About 79,000 tokens were received, which should cost 4.9 cents, and the balance fell by 5. Twelve of the replies were stopped after about a second. Written to the end, they would have cost some 5 cents more. The balance follows a minute or two late, and only in whole cents.

**One failure without a known cause.** Of ten long replies from DeepSeek, one failed after 36 seconds. The script did not keep the message, and it did not happen again.

**The tab.** By script, with the release build of `45d74fb`, and with real keys, clicks and wheel in a Ptyxis on a virtual X11 screen:

| Check | Ollama | DeepSeek |
|---|---|---|
| 1 Two lines, streaming, seconds | Passed, also while the model had to be loaded | Passed |
| 2 Stopping with `Esc` | Passed | Passed |
| 3 Scrolling during a reply | Passed, with keys and wheel | Passed, with keys and wheel |
| 4 `Ctrl+Q` with an unsent message | Passed | Passed |
| 5 Changing server, model and thinking | Passed, to DeepSeek | Passed, to Ollama |
| 6 A selection that is not saved | Passed: 191 s with thinking on, for one word | Passed |
| 7 Past thinking | Passed | Passed |
| 8 Killed during a reply | Passed | Passed |

For 6 with Ollama, the script itself reported a failure twice: it first waited only 150 seconds, and then did not find the answer on screen as soon as the reply ended. The answer was right in the dialog's file and in the copied reply, so the script probably looked too early.

**Tools in the tab.** By script on the same day, with the debug build of `2ea65eb`'s code and real keys in tmux, and the same small workspace:

| Check | Ollama | DeepSeek |
|---|---|---|
| 9 Looking first, then sending | Passed: 4 requests, about 150 s with the script's own pauses | Passed: 5 requests, about 11 s |
| 10 Refusing, then Always | Passed. The model said that it was refused | Passed. The model said that it was refused |
| 11 Changing server | Passed, to DeepSeek | Passed, to Ollama |
| 12 Opened again | Passed | Passed |

**Selecting in the messages.** By script on the same day, with a debug build, real mouse events in tmux and DeepSeek: check 13 passed. A part of the question that went over two rows was pasted in the box as one line, and Copy LLM Dialog, run from the palette, kept the Markdown of the reply. Copying to the desktop was not tried.

**Changing files.** By script on the same day, with `--ask SERVER FOLDER --edits` built from `2a28ad4`, and 20 tasks on a small made-up workspace: changing, inserting and deleting lines, lines that occur several times, CRLF, tabs, and changes in two files. The limit was 80% right.

| | Ollama, thinking off | DeepSeek |
|---|---|---|
| Right | 19 of 20 | 20 of 20 |
| Every change fitted at the first try | 19 of 20 | 20 of 20 |
| Steps in all | 45 | 49 |

In the task that went wrong, the text was there twice. The model corrected that after the error, but also added an empty line. Ollama ran without a GPU, and took 42 to 109 seconds for a task when nothing else used it.

On 30 December 2026, the 20 tasks were done again with yoke 0.1.5 and the same local model with [draft tokens turned off](llm-optimizations.md): 20 of 20 right, every change fitting at the first try in 18, 50 steps in all, 30 to 84 seconds for a task. A download ran on the server at the same time.

**Creating and replacing files.** By script on 31 December 2026, with `--ask SERVER FOLDER --edits` built from the first commit of #110: the 20 tasks above again with all three tools, and 20 new ones, such as a new module with the line that declares it, a file in a new folder, empty files, files that exist already or are ignored, and files to be rewritten completely. The limit was 80% right.

| | Ollama, thinking off | DeepSeek |
|---|---|---|
| New tasks right | 15 of 19, or 79% | 19 of 20 |
| Old tasks right | 10 of 10; the others were not run | 20 of 20 |
| `create_file` or `replace_file` where `edit_file` is right | Never | Never |

The local model is just below the limit. In 3 of its 4 misses, its call was garbled, and Ollama answered with an error (`status 500: expected element type <function> but have <parameter>`) before yoke got anything. That was not seen in the earlier trials. In the fourth, it imported a module by another name than it was told. The owner decided to release all the same, as the fault is not in yoke. The task with a file of more than 16,000 characters was not given to the local model. DeepSeek did it with one `create_file` and three `edit_file`. In its one miss, DeepSeek also created an empty `tests/__init__.py`, which nobody had asked for.

Check 17 passed with DeepSeek, with a debug build, real keys in tmux and a made-up workspace. It was not done with the local model.

**The stand-in for a classifier.** Check 18 passed on 31 December 2026 with DeepSeek, by script, with a debug build, real keys in tmux and a made-up workspace. It was not done with the local model.

**Changing files in the tab.** By script on 29 December, with debug builds, real keys in tmux and a small made-up workspace:

| Check | Ollama | DeepSeek |
|---|---|---|
| 14 Two files, then refusing | Passed. Nothing was changed on disk, and both tabs had recovery copies | Passed, the same |
| 15 Stopping after a change | Passed. The model saw that it was made | Passed, the same |

On 30 December 2026, both checks passed again with both servers, with the debug build of `da1c537`. Undoing was tried then too, with DeepSeek and changes in two files: one `Ctrl+Z` in each tab gave the old file back.

Check 15 was done once with each server on each day. On 30 December, neither model proposed the finished change again. In a separate script with the same question, the local model proposed the finished change again in 2 of 3 tries.

**Toolboxes and the system prompt in the tab.** By script on 30 December 2026, with a debug build, real keys in tmux and a small made-up workspace. The prompt still had the time zone in it:

| Check 16 | Ollama | DeepSeek |
|---|---|---|
| Without a workspace | **Failed**: `time` was not opened, and the number of days was made up. The question asked for one line: [see the measurements](archive/spec-llm-system-prompt.md#without-the-time-and-the-time-zone) | Passed |
| In a workspace | Passed. Only the file's result was asked about | Passed, the same |
| The user's instruction, and Show LLM System Prompt | Passed | Passed |

Found on the way: single line breaks in replies were shown as spaces. They are now kept.

By hand, on a Wayland desktop, with the release build of `5025401` and DeepSeek: a message of several lines was written with `Alt+Enter` and sent with `Enter`. The reply kept its line breaks, and its thinking was folded. The other checks were not repeated there.

### Tool servers on 31 December 2026

With web-tool-service 0.1.0, as yoke-web-service was called then, and SearXNG on the same machine, a debug build of yoke, and Tesseract unpacked beside the system, not installed.

| Check | Ollama, by `--ask` | DeepSeek, in the tab |
|---|---|---|
| A question that needs a search and pages | Passed: the right version of a crate, and the changes of its changelog, from 1 search and 3 pages. One site could not be reached, and the model used others. About 7 minutes, most of them for reading two pages | Passed, with 1 search and 2 pages |
| A scanned PDF | Passed: both dates of a filing were right | Passed, with a made-up scan |
| Each search and address | Was asked about first | Was asked about first |
| No server | | Passed: the header says `web: no server`, and the dialog goes on |

Then both services were installed by the README of yoke-web-service, with Tesseract from its package, and the release of yoke was tried with them: a search and a page with DeepSeek, and a scan with the local model. All passed. The first search failed, as the connection was gone for a moment, and the error said so for each engine.

Not tried: whether the services start at a real login, a server by SSH, and the email address with a real site.
