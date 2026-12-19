pub fn entitled() -> bool {
    false
}

pub fn access() -> Option<(bool, isize)> {
    None
}

pub fn request(done: impl FnOnce() + Send + 'static) {
    done();
}
