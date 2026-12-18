pub(super) fn text_of(found: Option<&[u8]>) -> Result<Option<String>, String> {
    found
        .map(|bytes| {
            std::str::from_utf8(bytes)
                .map(str::to_owned)
                .map_err(|_| "The saved secret isn't text, so Ardia leaves it alone.".to_owned())
        })
        .transpose()
}
