fn main() {
    let gitcl = vergen_gitcl::Gitcl::builder()
        .describe(true, true, None)
        .build();
    vergen_gitcl::Emitter::default()
        .add_instructions(&gitcl)
        .unwrap()
        .emit()
        .unwrap();
}
