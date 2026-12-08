use flowsheet_core::*;

pub struct ReactorSetup {
    pub spec: UnitSpec,
    pub library: ReactionLibrary,
}

impl ReactorSetup {
    pub fn from_spec(spec: UnitSpec) -> Self {
        Self {
            spec,
            library: ReactionLibrary::default(),
        }
    }

    pub fn with_reactions(
        mut spec: UnitSpec,
        reactions: impl IntoIterator<Item = ReactionDefinition>,
    ) -> Self {
        let mut library = ReactionLibrary::default();
        let (kind, _) = spec.reaction_set().unwrap();
        let set = library.add_set("Test set".into(), kind).unwrap();
        for definition in reactions {
            let id = library
                .add_reaction(NamedReaction {
                    source: None,
                    name: "Test reaction".into(),
                    definition,
                })
                .unwrap();
            assert!(library.include(set, id));
        }
        spec.set_reaction_set(Some(set));
        Self { spec, library }
    }

    pub fn apply(self, fs: &mut Flowsheet, id: UnitId) {
        fs.set_reactions(self.library);
        assert!(fs.set_spec(id, self.spec));
    }

    pub fn issues(&self, kind: UnitKind) -> Vec<SpecIssue> {
        let mut fs = Flowsheet::new();
        let id = fs.add_unit(kind);
        fs.set_reactions(self.library.clone());
        assert!(fs.set_spec(id, self.spec.clone()));
        fs.spec_issues(fs.unit(id).unwrap())
    }
}
