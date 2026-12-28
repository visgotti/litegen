//! Most methods of the stores' traits have a body of their own, which does nothing and says that it went well, so that a
//! test's stand-in for the database writes only what it needs. So a database that forgets one compiles: the server says
//! "done", and keeps nothing. This reads the traits, and what is written for both databases (`db/stores`), as
//! `engine_boundary_tests.rs` reads its files, and names what was forgotten.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use regex::Regex;

use crate::engine_boundary_tests::code_of;

/// `(trait, method)`: those whose body in the trait is right for a database too. Each only asks another method.
const MEANT: [(&str, &str); 4] =
    [("AccountStore", "change_own_password"), ("AccountStore", "update_user_with_revoked"), ("OrgStore", "app_model_access"), ("OrgStore", "org_model_pool")];

const TRAIT: &str = r"pub trait (\w+)[^{]*\{";
const STORE: &str = r"impl (\w+) for \$store \{";

/// The methods in each block of `source` that `opens` begins, by the trait it names, each with whether it has a body there.
fn methods(source: &str, opens: &str) -> BTreeMap<String, BTreeMap<String, bool>> {
    let [opens, method] = [opens, r"\bfn (\w+)"].map(|pattern| Regex::new(pattern).unwrap());
    let code = code_of(source, false);
    let blocks = opens.captures_iter(&code).map(|block| {
        let mut found = BTreeMap::new();
        // What stands outside of the block's own brackets: a method's head, up to its body or to the `;` that says it has none.
        let (mut depth, mut head) = (0, String::new());
        for c in code[block.get(0).unwrap().end()..].chars() {
            if depth == 0 && matches!(c, '{' | ';') {
                found.extend(method.captures(&head).map(|named| (named[1].to_string(), c == '{')));
                head.clear();
            }
            match c {
                '}' if depth == 0 => break,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                _ if depth == 0 => head.push(c),
                _ => {}
            }
        }
        (block[1].to_string(), found)
    });
    blocks.collect()
}

#[test]
fn a_database_writes_every_method_that_would_do_nothing_by_itself() {
    let db = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/db");
    let all = |folder: &str, opens: &str| {
        let files = std::fs::read_dir(db.join(folder)).unwrap().map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap());
        files.flat_map(|source| methods(&source, opens)).collect::<BTreeMap<_, _>>()
    };
    let (traits, written) = (all("traits", TRAIT), all("stores", STORE));
    let bodies: Vec<(&str, &str)> =
        traits.iter().flat_map(|(store, own)| own.iter().filter(|(_, body)| **body).map(|(method, _)| (store.as_str(), method.as_str()))).collect();
    assert!(traits.len() > 10 && bodies.len() > 150, "{} traits, {} bodies: they aren't written the way this reads them", traits.len(), bodies.len());
    let left: BTreeSet<(&str, &str)> = bodies.into_iter().filter(|(store, method)| written.get(*store).is_none_or(|own| !own.contains_key(*method))).collect();
    assert_eq!(
        left,
        BTreeSet::from(MEANT),
        "what the trait does by itself, for both databases: write it in db/stores, or say in MEANT that the trait's body is right"
    );
}

#[test]
fn the_reader_tells_a_method_with_a_body_from_one_without() {
    let source = r##"
        /// pub trait Things { fn in_a_comment(&self) {} }
        #[async_trait]
        pub trait Things: Send + Sync {
            /// One with a body; the next has none.
            #[allow(unused)]
            async fn kept(&self, _of: [u8; 2]) -> Result<Vec<(String, u8)>, Error> {
                fn inner() {}
                if let Some(_) = "}".find('{') { inner() }
                Ok(vec![])
            }
            fn asked(&self, id: &str) -> bool;
        }
        fn outside() {}
        impl Things for $store {
            fn asked(&self, id: &str) -> bool { sql(concat!("SELECT }", $now)) }
        }
    "##;
    let of = |all: &[(&str, bool)]| BTreeMap::from([("Things".to_string(), all.iter().map(|(name, body)| (name.to_string(), *body)).collect())]);
    assert_eq!(methods(source, TRAIT), of(&[("kept", true), ("asked", false)]));
    assert_eq!(methods(source, STORE), of(&[("asked", true)]));
}
