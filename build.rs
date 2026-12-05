fn main() {
    // Window class icon is looked up as resource ID 1 in the exe (see gpui windows platform).
    embed_resource::compile("assets/notes.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
