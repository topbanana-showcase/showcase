//! All of a player's reports opened by this version, on a COPY of them
//! (sessions, backups, ranked_history.json; no videos):
//! OPEN_COPY=<folder> cargo test --test open_copy -- --ignored --nocapture
use finals_core::store::Store;

#[test]
#[ignore]
fn opens_a_copy_of_the_reports() {
    let root = std::path::PathBuf::from(std::env::var("OPEN_COPY").expect("OPEN_COPY"));
    assert!(root.join("this-is-a-copy").exists(), "only ever a copy: put a file 'this-is-a-copy' in it");
    let st = Store::new(&root).unwrap();
    st.undo_swap().unwrap();
    println!("put in order: {:?}", st.upgrade_sessions());
    println!("ranked healed: {:?}", st.heal_ranked());
    println!("problem: {:?}", st.report_problem());
    // Written again whole, so a field this version doesn't keep shows.
    for s in st.list_sessions() {
        st.save_session(&s).unwrap();
    }
    println!("listed: {} ranked: {}", st.list_sessions().len(), st.ranked_history().len());
}
