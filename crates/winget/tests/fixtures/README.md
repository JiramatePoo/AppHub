# winget output fixtures

Captured from winget 1.29.379 on Windows 11 Home 26H2 (2026-12-07), stdout redirected (UTF-8, CRLF), bytes kept
exactly (see .gitattributes): pin_list, search_7zip, show_versions_jq, upgrade_none_pinned, upgrade_missing_id,
search_badsource.

upgrade_synthetic.txt is built in the same layout (columns padded by display width, as winget does) because this PC had no
pending upgrades: Thai name with a zero-width mark, '> 14.38' version, Store id, Unknown version, an id cut off with an
ellipsis, and the second 'explicit targeting' table that must be ignored.

