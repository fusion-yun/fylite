#[cfg(test)]
mod tests {
    use super::*;
    use super::super::inputs::{card_covers_shot, facts_endpoint};

    #[test]
    fn planned_passive_model_reaches_the_tree_for_every_declared_consumer() {
        for row in fi::PLAN_PORTS
            .iter()
            .filter(|row| row[1] == "passive_model")
        {
            let node = json::parse(&format!(r#"{{"type":"spo:ComputationPlan","prescribes_code":"code/{}","has_port_binding":[{{"binds_port":{{"port_name":"passive_model"}},"bound_to":{{"@type":"spo:InformationContentEntity","model_format":1,"groups":[{{"name":"vessel","resistivity":3.1e-7}}]}}}}]}}"#, row[0])).unwrap();
            let source = Source {
                path: PathBuf::from("planned-model.jsonld"),
                id: None,
                sha256: String::new(),
                bytes: 0,
            };
            let plan = compose(vec![(source, node)]).unwrap();
            let (slots, resolved) = resolve_inputs(&plan, Path::new(".")).unwrap();
            assert!(resolved[0].unresolved.is_none());
            assert_eq!(resolved[0].docs.len(), 1);
            let tree = plan_tree(&[], &[], &resolved, &slots);
            assert_eq!(
                tree.get("inputs/passive_model"),
                Some(&resolved[0].docs[0]),
                "{} lost the model",
                row[0]
            );
        }
    }

    #[test]
    fn raw_document_ports_reach_the_tree_inline_and_from_files() {
        let root = std::env::temp_dir().join(format!("fy-h22-docs-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("transport_plan.json"),
            r#"{"dt_s":0.01,"model":{"kind":"analytic"}}"#,
        )
        .unwrap();
        let node = json::parse(r#"{"type":"fyo:ScenarioSpecification","prescribes_code":"code/fge_interval","has_port_binding":[
            {"binds_port":{"port_name":"transport_plan"},"bound_endpoint":{"endpoint_uri":"transport_plan.json"}},
            {"binds_port":{"port_name":"equilibrium_plan"},"bound_to":{"solver":"picard","max_iter":25}},
            {"binds_port":{"port_name":"current_closure"},"bound_to":{"bootstrap":{"enabled":true}}},
            {"binds_port":{"port_name":"iteration_state"},"bound_to":{"pressure":{"fast_frac":0.1}}}]}"#).unwrap();
        let plan = compose(vec![(
            Source {
                path: root.join("plan.jsonld"),
                id: None,
                sha256: String::new(),
                bytes: 0,
            },
            node,
        )])
        .unwrap();
        let (slots, resolved) = resolve_inputs(&plan, &root).unwrap();
        assert!(resolved
            .iter()
            .all(|r| !r.open && r.unresolved.is_none() && r.docs.len() == 1));
        assert!(resolved[0].sha256.is_some());
        let tree = plan_tree(&[], &[], &resolved, &slots);
        assert_eq!(
            tree.get("inputs/transport_plan/dt_s").and_then(Node::as_f64),
            Some(0.01)
        );
        assert_eq!(
            tree.get("inputs/equilibrium_plan/solver")
                .and_then(Node::as_str),
            Some("picard")
        );
        assert!(matches!(
            tree.get("inputs/current_closure/bootstrap/enabled"),
            Some(Node::Bool(true))
        ));
        assert_eq!(
            tree.get("inputs/iteration_state/pressure/fast_frac")
                .and_then(Node::as_f64),
            Some(0.1)
        );
        assert!(!raw_document_port(
            &Plan {
                code: "code/discharge".into(),
                ..Default::default()
            },
            "options"
        ));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn incomplete_outer_loops_fail_without_rejecting_their_outputs() {
        let plan = Plan::default();
        for (status, expected) in [
            ("not_converged", "failed"),
            ("error", "failed"),
            ("converged", "succeeded"),
        ] {
            let native = json::parse(&format!(
                r#"{{"record":{{"fylite:convergence":{{"status":"{status}",
                "reason":"iteration_cap","moves":{{"dq0_rel":0.25}}}}}}}}"#
            ))
            .unwrap();
            let (out, _) = outcome_from_record(&native).unwrap();
            let rec = record(&RecordInputs {
                plan: &plan,
                plan_file: None,
                resolved: &[],
                kernel: None,
                kernel_sha256: None,
                outcome: Some(&out),
                refusal: None,
                produced: &[],
                started_at: "start".into(),
                ended_at: "end".into(),
                record_id: "run/test".into(),
                run_state: None,
            });
            assert_eq!(rec.get("run_state").and_then(Node::as_str), Some(expected));
            assert_eq!(
                out.record
                    .as_ref()
                    .unwrap()
                    .get("fylite:convergence/moves/dq0_rel")
                    .and_then(Node::as_f64),
                Some(0.25)
            );
        }
        let physical = Outcome {
            record: Some(json::parse(r#"{"status":"unphysical"}"#).unwrap()),
            ..Default::default()
        };
        assert_eq!(outcome_run_state(&physical), RunState::Succeeded);
    }

    #[test]
    fn repeated_step_references_use_the_latest_complete_document() {
        let mut plan = Plan::default();
        plan.inputs.push(Binding {
            bound: None,
            port: "equilibrium".into(),
            endpoint: None,
            inline: Some(json::parse(r#"{"id":"s3/equilibrium"}"#).unwrap()),
            note: None,
            from: None,
        });
        let by_ref = vec![
            (
                "s3/equilibrium".into(),
                json::parse(r#"{"psi":[1.0]}"#).unwrap(),
            ),
            (
                "s3/equilibrium".into(),
                json::parse(r#"{"psi":[2.0],"mapped_state":[3.0]}"#).unwrap(),
            ),
        ];
        chain_inputs(&mut plan, &Node::Null, &by_ref, &[]);
        assert_eq!(plan.inputs[0].inline, Some(by_ref[1].1.clone()));
    }

    #[test]
    fn raw_plan_ports_preserve_inline_computation_records_without_ids_slots() {
        let node = json::parse(r#"{"id":"compare","type":"fyo:ScenarioSpecification",
            "prescribes_code":"code/fge_interval","has_port_binding":[
            {"binds_port":{"port_name":"iteration_state"},"bound_to":{
              "type":"spo:ComputationRecord","id":"s3","executed_code":"code/reconstruction","inputs":[]}},
            {"binds_port":{"port_name":"transport_plan"},"bound_to":{
              "type":"spo:ComputationRecord","id":"s0","executed_code":"code/reconstruction","inputs":[]}}]}"#).unwrap();
        let plan = compose(vec![(
            Source {
                path: PathBuf::from("compare.jsonld"),
                id: None,
                sha256: String::new(),
                bytes: 0,
            },
            node,
        )])
        .unwrap();
        let (slots, resolved) = resolve_inputs(&plan, Path::new(".")).unwrap();
        assert!(slots.is_empty());
        assert_eq!(resolved.len(), 2);
        assert!(resolved
            .iter()
            .all(|r| !r.open && r.unresolved.is_none() && r.docs.len() == 1));
        let tree = plan_tree(&[], &[], &resolved, &slots);
        assert_eq!(
            tree.get("inputs/iteration_state/id")
                .and_then(Node::as_str),
            Some("s3")
        );
        assert_eq!(
            tree.get("inputs/transport_plan/id")
                .and_then(Node::as_str),
            Some("s0")
        );
    }

    #[test]
    fn structured_native_records_survive_without_numeric_fields() {
        let native = json::parse(
            r#"{"code":"code/forward","entry":"forward",
            "record":{"tiers":{"P":{"pressure":[10.0,20.0]}},"missing":null}}"#,
        )
        .unwrap();
        let (out, raw) = outcome_from_record(&native).unwrap();
        let docs = documents(&out, &raw, "test");
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].0, "entry");
        assert_eq!(docs[0].1.get("record"), native.get("record"));
        assert!(documents(
            &Outcome::default(),
            &RawOutcome {
                manifest: String::new(),
                data: vec![]
            },
            "test"
        )
        .is_empty());
    }

    #[test]
    fn numeric_bindings_reach_the_tree_without_a_document() {
        let plan = compose(vec![(Source { path: PathBuf::from("test"), id: None,
            sha256: String::new(), bytes: 0 }, json::parse(r#"{
            "type":"fyo:ScenarioSpecification","prescribes_code":"code/pressure","has_port_binding":[
            {"binds_port":{"port_name":"ne"},"bound_to":[1.0,2.0]},
            {"binds_port":{"port_name":"discharge/fylite:pressure"},"bound_to":[3.0,4.0]}]}"#).unwrap())]).unwrap();
        let (slots, resolved) = resolve_inputs(&plan, Path::new(".")).unwrap();
        let tree = plan_tree(&[], &[], &resolved, &slots);
        assert_eq!(
            tree.get("inputs/ne").and_then(Node::to_f64_vec),
            Some(vec![1.0, 2.0])
        );
        assert_eq!(
            tree.get("inputs/discharge/fylite:pressure")
                .and_then(Node::to_f64_vec),
            Some(vec![3.0, 4.0])
        );
        let plan = compose(vec![(Source { path: PathBuf::from("overlap"), id: None,
            sha256: String::new(), bytes: 0 }, json::parse(r#"{
            "type":"fyo:ScenarioSpecification","prescribes_code":"code/pressure","has_port_binding":[
            {"binds_port":{"port_name":"core_profiles"},"bound_to":{"@type":"fyo:core_profiles","profiles_1d":{"electrons":{"temperature":[1.0,2.0]}}}},
            {"binds_port":{"port_name":"core_profiles/profiles_1d/electrons/temperature"},"bound_to":[3.0,4.0]}]}"#).unwrap())]).unwrap();
        let (slots, resolved) = resolve_inputs(&plan, Path::new(".")).unwrap();
        let tree = plan_tree(&[], &[], &resolved, &slots);
        assert_eq!(
            tree.get("inputs/core_profiles/profiles_1d/electrons/temperature")
                .and_then(Node::to_f64_vec),
            Some(vec![3.0, 4.0])
        );
    }

    #[test]
    fn run_handles_read_the_qualified_core_source_field() {
        let out = Outcome {
            fields: vec![FieldRef {
                ids: "core_sources".into(),
                path: "source/0/profiles_1d/j_parallel".into(),
                units: "A.m^-2".into(),
                offset: 0,
                len: 2,
                dims: vec![2],
            }],
            ..Default::default()
        };
        let done = vec![(
            "beam".into(),
            out,
            RawOutcome {
                manifest: String::new(),
                data: vec![1.25, -0.5],
            },
        )];
        assert_eq!(
            run_handle_value(
                "x+run://beam/core_sources/source/0/profiles_1d/j_parallel",
                &done
            )
            .unwrap(),
            vec![1.25, -0.5]
        );
        assert_eq!(
            run_handle_value("x+run://beam/source/0/profiles_1d/j_parallel", &done).unwrap(),
            vec![1.25, -0.5]
        );
    }

    #[test]
    fn declared_discharge_fields_are_a_document_not_raw_entry_fields() {
        let native = json::parse(
            r#"{"code":"code/pressure","entry":"pressure",
            "fields":{"discharge":{"fylite:pressure":{"data":[3.0,4.0],"units":"Pa"}}}}"#,
        )
        .unwrap();
        let (out, raw) = outcome_from_record(&native).unwrap();
        let docs = documents(&out, &raw, "test");
        assert_eq!(docs.len(), 1);
        assert_eq!(docs[0].0, "discharge");
        assert_eq!(
            docs[0].1.get("fylite:pressure").and_then(Node::to_f64_vec),
            Some(vec![3.0, 4.0])
        );
    }

    #[test]
    fn the_record_keeps_the_shot_and_actual_provider_resolution() {
        let mut plan = Plan::default();
        plan.discharge = Some(json::parse(r#"{"pulse_number":70754,"device":"east"}"#).unwrap());
        let device = json::parse(
            r#"{"@type":"fyo:DeviceDescription","provenance":{
            "fyo:provider_resolution":{"@type":"fyo:ProviderResolutionRecord","pulse_number":70754,
            "provider_selection":[{"selected_dataset":"magnetics","description_provider":"pcs",
            "selection_reason":"the chain's provider covers this shot"}]}}}"#,
        )
        .unwrap();
        let resolved = vec![Resolved {
            port: "device".into(),
            storage_uri: None,
            source_path: None,
            sha256: None,
            bytes: None,
            slots: Vec::new(),
            open: false,
            unresolved: None,
            docs: vec![device.clone()],
        }];
        let make = |resolved: &[Resolved]| {
            record(&RecordInputs {
                plan: &plan,
                plan_file: None,
                resolved,
                kernel: None,
                kernel_sha256: None,
                run_state: Some(RunState::Succeeded),
                outcome: None,
                refusal: None,
                produced: &[],
                started_at: String::new(),
                ended_at: String::new(),
                record_id: "test".into(),
            })
        };
        let rec = make(&resolved);
        assert_eq!(
            rec.get("about_discharge/pulse_number")
                .and_then(Node::as_i64),
            Some(70754)
        );
        assert_eq!(
            rec.get("provenance/fyo:provider_resolution"),
            device.get("provenance/fyo:provider_resolution")
        );
        assert!(make(&[]).get("provenance").is_none());
    }

    #[test]
    fn generated_equilibrium_carries_its_declared_flux_gauge() {
        let mut out = Outcome::default();
        out.fields.push(FieldRef {
            ids: "equilibrium".into(),
            path: "time_slice/profiles_1d/q".into(),
            units: "1".into(),
            offset: 0,
            len: 1,
            dims: vec![1],
        });
        let raw = RawOutcome {
            manifest: String::new(),
            data: vec![1.5],
        };
        assert!(documents(&out, &raw, "test")[0]
            .1
            .get("fylite:psi_convention")
            .is_none());
        out.facts.push(("cocos".into(), "1".into(), 17.0));
        let docs = documents(&out, &raw, "test");
        assert_eq!(
            docs[0]
                .1
                .get("fylite:psi_convention")
                .and_then(Node::as_f64),
            Some(17.0)
        );
        assert!(matches!(docs[0].1.get("time_slice"), Some(Node::List(_))));
        assert_eq!(
            docs[0]
                .1
                .get("time_slice/0/profiles_1d/q")
                .and_then(Node::to_f64_vec),
            Some(vec![1.5])
        );
    }

    #[test]
    fn iso_dates_are_civil() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(951782400), "2000-02-29T00:00:00Z");
        assert_eq!(iso_utc(1788307200), "2026-09-02T00:00:00Z");
    }

    #[test]
    fn explicit_paths_index_the_declared_aos() {
        assert_eq!(
            explicit_path("time_slice/profiles_1d/q"),
            "time_slice/0/profiles_1d/q"
        );
        assert_eq!(
            explicit_path("source/1/profiles_1d/j_parallel"),
            "source/1/profiles_1d/j_parallel"
        );
        assert_eq!(explicit_path("time"), "time");
        assert_eq!(explicit_path("source"), "source");
        assert_eq!(explicit_path("model"), "model");
    }

    #[test]
    fn raw_source_vector_keeps_its_shape_beside_typed_source_aos() {
        let mut out = Outcome::default();
        out.fields.push(FieldRef {
            ids: String::new(),
            path: "source".into(),
            units: "1".into(),
            offset: 0,
            len: 2,
            dims: vec![2],
        });
        out.fields.push(FieldRef {
            ids: "core_sources".into(),
            path: "source/1/profiles_1d/j_parallel".into(),
            units: "A.m^-2".into(),
            offset: 2,
            len: 2,
            dims: vec![2],
        });
        let raw = RawOutcome {
            manifest: String::new(),
            data: vec![12., 3., 4., 5.],
        };
        let docs = documents(&out, &raw, "test");
        let entry = &docs.iter().find(|(ids, _)| ids == "entry").unwrap().1;
        assert!(matches!(entry.get("source"), Some(Node::Array(_))));
        assert_eq!(
            entry.get("source").and_then(Node::to_f64_vec),
            Some(vec![12., 3.])
        );
        let typed = &docs
            .iter()
            .find(|(ids, _)| ids == "core_sources")
            .unwrap()
            .1;
        assert!(matches!(typed.get("source"), Some(Node::List(_))));
        assert_eq!(
            typed
                .get("source/1/profiles_1d/j_parallel")
                .and_then(Node::to_f64_vec),
            Some(vec![4., 5.])
        );
    }

    #[test]
    fn a_corpus_style_plan_composes_and_overrides() {
        let a = json::parse(
            r#"{"id": "cases/x", "type": "fyo:ScenarioSpecification",
            "prescribes_code": {"id": "code/evolve"},
            "parameters": [{"sets_parameter": "code/evolve#chi0", "literal_value": 0.4},
                           {"sets_parameter": "code/evolve#species", "literal_value": "Ne"}]}"#,
        )
        .unwrap();
        let b = json::parse(r#"{"type": "spo:ComputationPlan",
            "spo:has_parameter_setting": [{"spo:sets_parameter": {"@id": "code/evolve#chi0"}, "spo:literal_value": 0.6}]}"#).unwrap();
        let src = |n: &str| Source {
            path: PathBuf::from(n),
            id: None,
            sha256: String::new(),
            bytes: 0,
        };
        let mut plan = compose(vec![(src("a"), a), (src("b"), b)]).unwrap();
        assert_eq!(plan.id, "plan");
        assert_eq!(plan.bar(), "evolve");
        let chi0 = plan.settings.iter().find(|s| s.name == "chi0").unwrap();
        assert_eq!(chi0.value, Node::Float(0.6));
        assert_eq!(chi0.from, Some(1));
        plan.set_override("nsteps=12").unwrap();
        let (numbers, texts) = plan.kernel_settings().unwrap();
        assert!(numbers.iter().any(|(k, v)| k == "nsteps" && *v == 12.0));
        assert!(texts.iter().any(|(k, v)| k == "species" && v == "Ne"));
    }

    /// ★The two chaining rules, judged without a kernel: a bare `{id}` reference
    /// becomes the earlier step's document; `carry_forward` binds the previous
    /// step's documents on their IDS ports, but never over a port the step
    /// binds itself; and a reference to nothing stays a bare reference (so that
    /// `resolve_inputs` reports it, rather than this function inventing one).
    #[test]
    fn steps_chain_by_reference_and_by_carry_forward() {
        let root = json::parse(r##"{"id": "s", "type": "fyo:ScenarioSpecification",
            "has_occurrent_part": [
              {"id": "one", "type": "fyo:ScenarioSpecification", "prescribes_code": {"id": "code/ladder"}},
              {"id": "two", "type": "fyo:ScenarioSpecification", "prescribes_code": {"id": "code/steady_current"},
               "fylite:carry_forward": true,
               "inputs": [
                 {"binds_port": {"port_name": "core_profiles"}, "bound_to": {"id": "#one/core_profiles"}},
                 {"binds_port": {"port_name": "equilibrium"},
                  "bound_to": {"@type": "fyo:equilibrium", "vacuum_toroidal_field": {"b0": [6.0]}, "time": [0.0]}},
                 {"binds_port": {"port_name": "ec_launchers"}, "bound_to": {"@type": "fyo:ec_launchers", "beam": {"mode": 1}}},
                 {"binds_port": {"port_name": "nbi"}, "bound_to": {"id": "nowhere/nbi"}}
               ]}]}"##).unwrap();
        let steps = steps_of(&root).expect("two steps");
        assert_eq!(steps.len(), 2);
        let src = |n: &str| Source {
            path: PathBuf::from(n),
            id: None,
            sha256: String::new(),
            bytes: 0,
        };
        let mut plan = compose(vec![(src("two"), steps[1].clone())]).unwrap();
        let eq_doc = json::parse(r#"{"@type": "fyo:equilibrium", "time": [1.0], "time_slice": {"profiles_1d": {"q": [1.5]}}}"#).unwrap();
        let cp_doc =
            json::parse(r#"{"@type": "fyo:core_profiles", "profiles_1d": {"q": [1.0, 2.0]}}"#)
                .unwrap();
        let by_ref = vec![("one/core_profiles".to_string(), cp_doc.clone())];
        let prev = vec![
            ("equilibrium".to_string(), eq_doc.clone()),
            ("core_profiles".to_string(), cp_doc.clone()),
        ];
        chain_inputs(&mut plan, &steps[1], &by_ref, &prev);
        let port = |p: &str| {
            plan.inputs
                .iter()
                .find(|b| b.port == p)
                .expect(p)
                .inline
                .clone()
                .unwrap()
        };
        //: rule 1: the `#one/core_profiles` reference became the document
        assert!(port("core_profiles").get("profiles_1d").is_some());
        //: a reference to no earlier step stays a bare reference — NOT silently carried over
        assert_eq!(port("nbi").as_map().map(|m| m.len()), Some(1));
        //: rule 3: the step's own equilibrium (the map) received the previous step's fields
        //: (the ladder rows), the produced value winning where both carry one (`time`)
        let eq = port("equilibrium");
        assert!(
            eq.get("vacuum_toroidal_field").is_some(),
            "the step's own field was lost in the merge"
        );
        assert!(
            eq.get("time_slice").is_some(),
            "the produced ladder rows were not merged in"
        );
        assert_eq!(
            eq.get("time"),
            Some(&Node::Array(Array::vec_f64(vec![1.0]))),
            "the produced value must win"
        );
        //: rule 2 never touches a port the previous step did not produce
        assert!(port("ec_launchers").get("beam").is_some());
        //: and every port is bound exactly once
        let mut ports: Vec<&str> = plan.inputs.iter().map(|b| b.port.as_str()).collect();
        ports.sort();
        ports.dedup();
        assert_eq!(
            ports.len(),
            plan.inputs.len(),
            "a port was bound twice: {:?}",
            plan.inputs.iter().map(|b| &b.port).collect::<Vec<_>>()
        );
        //: a root without steps says so
        assert!(steps_of(&steps[0]).is_none());
    }

    /// ★PLAN H-35 option 2: a card named with ?shot= must record a range covering it.
    #[test]
    fn a_facts_card_named_with_a_shot_must_cover_it() {
        let dir = std::env::temp_dir().join(format!("fylite_card_shot_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ranged = dir.join("ranged.yaml");
        std::fs::write(
            &ranged,
            "_selection:\n  magnetics: efit\n_valid_shots: [137985, 137985]\n",
        )
        .unwrap();
        let open = dir.join("open.yaml");
        std::fs::write(&open, "_valid_shots: [97034, null]\n").unwrap();
        let bare = dir.join("bare.yaml");
        std::fs::write(&bare, "_machine: EAST\n").unwrap();
        assert!(card_covers_shot("x", &ranged, "shot=137985").is_ok());
        let out = card_covers_shot("x", &ranged, "shot=137986").unwrap_err();
        assert!(out.contains("outside") && out.contains("efit"), "{out}");
        assert!(card_covers_shot("x", &open, "shot=160000").is_ok());
        assert!(card_covers_shot("x", &open, "shot=70754").is_err());
        assert!(card_covers_shot("x", &bare, "shot=137985")
            .unwrap_err()
            .contains("records no `_valid_shots`"));
        assert!(
            card_covers_shot("x", &ranged, "measurement_chain=efit_east")
                .unwrap_err()
                .contains("only query")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ★The kinetic-reconstruction plan (fy_kernel) binds the generated variant with ?shot=,
    /// and the plan's resolver entry names the same thing without a file — both on the staged
    /// EAST corpus, when this checkout has one.
    #[test]
    fn the_staged_east_variant_and_the_resolver_entry_answer_for_137985() {
        //: the variant generated for the pcs_east chain (`tools/abox-to-facts.py east --shot 137985
        //: --measurement-chain pcs_east -o dist/facts/device/east/variants/pcs`; the efit_east variant
        //: this used left with the user ruling 2026-09-15)
        let variant = "facts:device/east/variants/pcs/east/east_device.yaml?shot=137985";
        let Some(root) = crate::data_ops::facts_repo_facts() else {
            eprintln!("skip: no staged dist/facts in this checkout");
            return;
        };
        if !root
            .join("device/east/variants/pcs/east/east_device.yaml")
            .is_file()
            || !root.join("device/east/east_resolution.jsonld").is_file()
        {
            eprintln!("skip: the staged corpus has no EAST variant / resolution document");
            return;
        }
        crate::data_ops::use_roots(Some(vec![root.clone()]));
        let card = facts_endpoint(variant).unwrap().unwrap();
        assert!(card.ends_with("variants/pcs/east/east_device.yaml"));
        //: `pcs` declares no shot range, so a card generated for a shot vouches for that shot alone
        assert!(facts_endpoint(&variant.replace("137985", "160000"))
            .unwrap()
            .unwrap_err()
            .contains("outside"));
        let entry = facts_endpoint("facts:device/east?shot=137985&measurement_chain=pcs_east")
            .unwrap()
            .unwrap();
        let n = crate::data_ops::read_raw_path(&entry).unwrap();
        assert_eq!(
            n.get("magnetics/fylite:provider").and_then(|v| v.as_str()),
            Some("pcs")
        );
        assert_eq!(
            n.get("magnetics/measurement_chain")
                .and_then(|v| v.as_str()),
            Some("pcs_east")
        );
        //: (a numeric list read back from disk is an array: compare values, not spellings)
        let range = |x: &Node| x.get("_valid_shots").and_then(|v| v.to_f64_vec());
        assert_eq!(range(&n), Some(vec![137985.0, 137985.0]));
        //: the variant card and the entry are the same providers and the same range
        let v = crate::data_ops::read_raw_path(&card).unwrap();
        assert_eq!(range(&v), range(&n));
        assert_eq!(
            v.get("magnetics/fylite:provider"),
            n.get("magnetics/fylite:provider")
        );
        crate::data_ops::use_roots(None);
    }

    /// ★The plan's resolver entry (2026-09-13 rulings: the rule lives only in the runtime; the
    /// measurement chain decides): `facts:device/<id>?shot=N&measurement_chain=C` resolves the entry's
    /// card at use time, and nothing else is a query key.
    #[test]
    fn a_facts_entry_resolves_by_shot_and_measurement_chain() {
        let root =
            std::env::temp_dir().join(format!("fylite_entry_resolve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let d = root.join("device").join("resolvetest");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("rights.json"), "{}").unwrap();
        std::fs::write(root.join("device").join("resolvetest.jsonld"),
            r#"{"_basis": "?", "magnetics": {"fylite:provider": "pcs"}, "provenance": {"source_files": {}}}"#).unwrap();
        let group =
            |p: &str| format!(r#"{{"document": {{"magnetics": {{"fylite:provider": "{p}"}}}}}}"#);
        std::fs::write(d.join("resolvetest_resolution.jsonld"), format!(r#"{{"@type": "fylite:DeviceResolution",
            "resolved_ids": ["magnetics"],
            "manifest": {{"measurement_chains": {{"pcs_east": {{"kind": "mdsplus_tree", "tree": "pcs_east"}},
                                                  "east": {{"kind": "mdsplus_tree", "tree": "east"}},
                                                  "efit_east": {{"kind": "mdsplus_tree", "tree": "efit_east"}}}},
              "providers": {{"magnetics": {{"default": "pcs", "available": {{
                "base": {{"backend": "static", "valid_shots": [0, 97030], "measurement_chain": "east"}},
                "east_new": {{"backend": "static", "valid_shots": [97034, null], "measurement_chain": "east"}},
                "pcs": {{"backend": "static", "valid_shots": null, "measurement_chain": "pcs_east"}},
                "efit": {{"backend": "static", "valid_shots": null, "measurement_chain": "efit_east"}}}}}}}}}},
            "variants": {{"magnetics": {{"base": {}, "east_new": {}, "pcs": {}, "efit": {}}}}}}}"#,
            group("base"), group("east_new"), group("pcs"), group("efit"))).unwrap();
        crate::data_ops::use_roots(Some(vec![root.clone()]));
        let provider = |q: &str| -> Result<String, String> {
            let p = facts_endpoint(&format!("facts:device/resolvetest?{q}")).unwrap()?;
            let n = crate::data_ops::read_raw_path(&p).unwrap();
            Ok(n.get("magnetics/fylite:provider")
                .and_then(|v| v.as_str())
                .unwrap()
                .to_string())
        };
        //: ★2026-09-14 (user ruling): no chain resolves within the chain of the manifest default
        //: (`pcs` in `pcs_east`) whatever the shot; a named chain still resolves by shot within itself
        assert_eq!(provider("shot=70754").unwrap(), "pcs");
        assert_eq!(provider("shot=137985").unwrap(), "pcs");
        assert_eq!(
            provider("shot=70754&measurement_chain=east").unwrap(),
            "base"
        );
        assert_eq!(
            provider("shot=137985&measurement_chain=east").unwrap(),
            "east_new"
        );
        assert_eq!(
            provider("shot=137985&measurement_chain=efit_east").unwrap(),
            "efit"
        );
        //: a gap inside the chain, an undeclared chain — each refused by name
        let gap = provider("shot=97032&measurement_chain=east").unwrap_err();
        assert!(gap.contains("97032") && gap.contains("\"east\""), "{gap}");
        assert!(provider("shot=137985&measurement_chain=est2")
            .unwrap_err()
            .contains("not declared"));
        //: the removed request keys are refused by name
        for (q, key) in [
            ("shot=137985&provider=magnetics=efit", "`provider`"),
            ("shot=137985&basis=est2", "`basis`"),
            ("time=4", "`time`"),
        ] {
            let e = provider(q).unwrap_err();
            assert!(e.contains(key) && e.contains("takes ?shot="), "{e}");
        }
        crate::data_ops::use_roots(None);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// ★PLAN H-21: `has_step` runs the steps that prescribe a code and names the rest.
    #[test]
    fn has_step_runs_the_coded_steps_and_names_the_declarations() {
        let root = json::parse(
            r##"{"id": "p", "has_step": [
              {"id": "s0", "prescribes_code": "code/forward"},
              {"id": "s1", "prescribes_code": {"id": "code/ladder"}},
              {"id": "s4", "type": "fyo:ScenarioSpecification", "has_step": ["s0", "s1"]}]}"##,
        )
        .unwrap();
        let steps = steps_of(&root).expect("two coded steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(declared_not_run(&root), vec!["s4".to_string()]);
        //: the bare spo spellings compose: settings and bindings are not dropped
        let step = json::parse(r##"{"id": "s1", "type": "spo:ComputationPlan", "prescribes_code": "code/ladder",
              "has_parameter_setting": [{"sets_parameter": "code/ladder#n_surfaces", "literal_value": 8}],
              "has_port_binding": [{"binds_port": {"port_name": "equilibrium/time_slice/profiles_2d/psi"}, "bound_to": [1.0, 2.0]}]}"##).unwrap();
        let src = Source {
            path: PathBuf::from("s1"),
            id: None,
            sha256: String::new(),
            bytes: 0,
        };
        let plan = compose(vec![(src, step)]).unwrap();
        assert_eq!(plan.settings.len(), 1, "has_parameter_setting was dropped");
        assert_eq!(plan.inputs.len(), 1, "has_port_binding was dropped");
    }

    /// ★PLAN H-21: a run handle reads an earlier step's field (whole, or one column) or
    /// fact, lands in the tree under the port's path, and refuses by name when it cannot.
    #[test]
    fn run_handles_resolve_fields_columns_and_facts() {
        let o = Outcome {
            code: "code/forward".into(),
            fields: vec![
                FieldRef {
                    ids: String::new(),
                    path: "boundary".into(),
                    units: "m".into(),
                    offset: 0,
                    len: 6,
                    dims: vec![3, 2],
                },
                FieldRef {
                    ids: String::new(),
                    path: "psi".into(),
                    units: "Wb".into(),
                    offset: 6,
                    len: 2,
                    dims: vec![2],
                },
            ],
            facts: vec![("psi_axis".into(), "Wb".into(), -0.5)],
            ..Default::default()
        };
        let raw = RawOutcome {
            manifest: String::new(),
            data: vec![1.0, 10.0, 2.0, 20.0, 3.0, 30.0, 7.0, 8.0],
        };
        let done = vec![("s0".to_string(), o, raw)];
        assert_eq!(
            run_handle_value("x+run://s0/boundary#col=0", &done).unwrap(),
            vec![1.0, 2.0, 3.0]
        );
        assert_eq!(
            run_handle_value("x+run://s0/boundary#col=1", &done).unwrap(),
            vec![10.0, 20.0, 30.0]
        );
        assert_eq!(
            run_handle_value("x+run://s0/psi_axis", &done).unwrap(),
            vec![-0.5]
        );
        //: the latest entry under an id answers (a later round, or the loop's back edge)
        let mut later = done.clone();
        let mut o2 = later[0].1.clone();
        o2.facts = vec![("psi_axis".into(), "Wb".into(), -0.7)];
        later.push(("s0".to_string(), o2, later[0].2.clone()));
        assert_eq!(
            run_handle_value("x+run://s0/psi_axis", &later).unwrap(),
            vec![-0.7]
        );
        for bad in [
            "x+run://s0/nothing",
            "x+run://s9/psi",
            "x+run://s0/psi#col=0",
            "x+run://s0/psi#row=1",
        ] {
            assert!(run_handle_value(bad, &done).is_err(), "{bad} resolved");
        }
        let step = json::parse(r##"{"id": "s1", "type": "spo:ComputationPlan", "prescribes_code": "code/ladder", "has_port_binding": [
              {"binds_port": {"port_name": "equilibrium/time_slice/profiles_2d/psi"}, "bound_to": "x+run://s0/psi"}]}"##).unwrap();
        let resolved = resolve_run_handles(&step, &done).unwrap();
        let src = Source {
            path: PathBuf::from("s1"),
            id: None,
            sha256: String::new(),
            bytes: 0,
        };
        let plan = compose(vec![(src, resolved)]).unwrap();
        assert_eq!(
            plan.inputs[0].inline.as_ref().and_then(numbers_of),
            Some(vec![7.0, 8.0])
        );
        let mut tree = plan_tree(&[], &[], &[], &[]);
        inject_inline_numbers(&mut tree, &plan).unwrap();
        let leaf = tree
            .walk("inputs/equilibrium/time_slice/profiles_2d/psi", false)
            .and_then(numbers_of);
        assert_eq!(leaf, Some(vec![7.0, 8.0]));
    }

    #[test]
    fn profile_aos_materializes_core_profiles_with_mixed_typed_and_numeric_paths() {
        let rec = json::parse(r#"{"fields":{
            "core_profiles":{"profiles_1d":{"electrons":{"density":{"data":[8.0,7.0],"units":"m^-3"}}}},
            "equilibrium":{"time_slice":{"profiles_1d":{"q":{"data":[1.0,2.0],"units":"1"}}}}},
            "document_fields":[{"ids":"core_profiles","path":"profiles_1d/0/ion/0/name","value":"D"}]}"#).unwrap();
        let (out, raw) = outcome_from_record(&rec).unwrap();
        let docs = documents(&out, &raw, "r");
        let cp = &docs.iter().find(|(id, _)| id == "core_profiles").unwrap().1;
        assert!(cp.get("profiles_1d").unwrap().as_list().is_some());
        assert_eq!(
            numbers_of(cp.get("profiles_1d/0/electrons/density").unwrap()),
            Some(vec![8.0, 7.0])
        );
        assert_eq!(
            cp.get("profiles_1d/0/ion/0/name").and_then(Node::as_str),
            Some("D")
        );
        let eq = &docs.iter().find(|(id, _)| id == "equilibrium").unwrap().1;
        assert!(eq
            .get("time_slice/0/profiles_1d")
            .unwrap()
            .as_map()
            .is_some());
        assert_eq!(
            numbers_of(eq.get("time_slice/0/profiles_1d/q").unwrap()),
            Some(vec![1.0, 2.0])
        );
        assert_eq!(
            explicit_path_for("core_profiles", "profiles_1d/ion/name"),
            "profiles_1d/0/ion/0/name"
        );
        assert_eq!(
            explicit_path_for("equilibrium", "time_slice/profiles_1d/q"),
            "time_slice/0/profiles_1d/q"
        );
        let bad = json::parse(r#"{"document_fields":[{"ids":"core_profiles","path":"profiles_1d/ion/name","value":"D"},
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/name","value":"T"}]}"#).unwrap();
        assert!(outcome_from_record(&bad).is_err());
    }

    #[test]
    fn typed_document_fields_join_identity_and_density_on_real_aos_lists() {
        let rec = json::parse(r#"{"code":"test/typed","fields":{"core_profiles":{"profiles_1d":{"0":{"ion":{"0":{"density_thermal":{"data":[8.0,7.0,6.0],"units":"m^-3"}}}}}}},"document_fields":[
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/name","value":"Ne\\tag\t\n氖\""},
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/element","value":[{"a":20.0,"z_n":10}]},
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/z_ion","value":10.0}] }"#).unwrap();
        let (out, raw) = outcome_from_record(&rec).unwrap();
        assert_eq!(raw.data, vec![8.0, 7.0, 6.0]);
        let docs = documents(&out, &raw, "r");
        assert_eq!(docs.len(), 1);
        let d = &docs[0].1;
        assert!(d.get("profiles_1d").unwrap().as_list().is_some());
        assert!(d.get("profiles_1d/0/ion").unwrap().as_list().is_some());
        assert_eq!(
            d.get("profiles_1d/0/ion/0/name").and_then(Node::as_str),
            Some("Ne\\tag\t\n氖\"")
        );
        assert_eq!(
            d.get("profiles_1d/0/ion/0/element/0/z_n")
                .and_then(Node::as_i64),
            Some(10)
        );
        assert_eq!(
            field_labels(&out, "core_profiles"),
            vec![
                "profiles_1d/0/ion/0/density_thermal [m^-3] [3]",
                "profiles_1d/0/ion/0/name",
                "profiles_1d/0/ion/0/element",
                "profiles_1d/0/ion/0/z_ion"
            ]
        );
        assert_eq!(
            numbers_of(d.get("profiles_1d/0/ion/0/density_thermal").unwrap()),
            Some(raw.data)
        );
    }

    #[test]
    fn typed_document_fields_manifest_and_tree_materialize_the_same_document() {
        let raw = RawOutcome { manifest: "code\ttest/typed\nfield\tcore_profiles\tprofiles_1d/0/ion/0/density_thermal\tm^-3\t0\t2\t2\ndocfield\tcore_profiles\tprofiles_1d/0/ion/0/name\t\"Ne\"\ndocfield\tcore_profiles\tprofiles_1d/0/ion/0/element\t[{\"a\":20.0,\"z_n\":10}]\n".into(), data: vec![8.0,7.0] };
        let flat = documents(&parse_outcome(&raw).unwrap(), &raw, "r");
        let record = json::parse(r#"{"fields":{"core_profiles":{"profiles_1d":{"0":{"ion":{"0":{"density_thermal":{"data":[8.0,7.0],"units":"m^-3"}}}}}}},"document_fields":[
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/name","value":"Ne"},
            {"ids":"core_profiles","path":"profiles_1d/0/ion/0/element","value":[{"a":20.0,"z_n":10}]}]}"#).unwrap();
        let (out, raw) = outcome_from_record(&record).unwrap();
        assert_eq!(flat, documents(&out, &raw, "r"));
    }

    #[test]
    fn typed_document_fields_can_produce_a_document_without_numeric_fields() {
        let rec = json::parse(r#"{"document_fields":[{"ids":"core_profiles","path":"profiles_1d/0/ion/0/name","value":"D"}]}"#).unwrap();
        let (out, raw) = outcome_from_record(&rec).unwrap();
        assert!(raw.data.is_empty());
        let docs = documents(&out, &raw, "r");
        assert_eq!(
            docs[0]
                .1
                .get("profiles_1d/0/ion/0/name")
                .and_then(Node::as_str),
            Some("D")
        );
    }

    #[test]
    fn typed_document_fields_refuse_incomplete_and_conflicting_envelopes() {
        for source in [
            r#"{"document_fields":{}}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"ion/0/name"}]}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"","value":"D"}]}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"ion/0/name","value":"D"},{"ids":"core_profiles","path":"ion/0/name","value":"T"}]}"#,
            r#"{"fields":{"core_profiles":{"x":{"data":[1.0],"units":"1"}}},"document_fields":[{"ids":"core_profiles","path":"x","value":"D"}]}"#,
        ] {
            assert!(
                outcome_from_record(&json::parse(source).unwrap()).is_err(),
                "{source}"
            );
        }
        for manifest in [
            "docfield\tcore_profiles\tion/name\n",
            "docfield\tcore_profiles\tion/name\tinvalid\n",
        ] {
            assert!(parse_outcome(&RawOutcome {
                manifest: manifest.into(),
                data: Vec::new()
            })
            .is_err());
        }
    }

    #[test]
    fn typed_document_fields_refuse_ambiguous_document_addresses() {
        for source in [
            r#"{"document_fields":[{"ids":"equilibrium","path":"time_slice/x","value":1},{"ids":"equilibrium","path":"/time_slice/0/x/","value":2}]}"#,
            r#"{"document_fields":[{"ids":"","path":"x","value":1},{"ids":"entry","path":"x","value":2}]}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"x","value":"D"},{"ids":"core_profiles","path":"x/y","value":1}]}"#,
            r#"{"fields":{"core_profiles":{"x":{"data":[1.0],"units":"1"}}},"document_fields":[{"ids":"core_profiles","path":"x/y","value":"D"}]}"#,
            r#"{"fields":{"core_profiles":{"x":{"y":{"data":[1.0],"units":"1"}}}},"document_fields":[{"ids":"core_profiles","path":"x","value":"D"}]}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"@type","value":"D"}]}"#,
            r#"{"document_fields":[{"ids":"core_profiles","path":"///","value":"D"}]}"#,
            r#"{"document_fields":[{"ids":"core/profiles","path":"x","value":"D"}]}"#,
        ] {
            assert!(
                outcome_from_record(&json::parse(source).unwrap()).is_err(),
                "{source}"
            );
        }
    }

    #[test]
    fn workflow_steps_of_handles_jsonld_star_workflow_and_rejects_legacy_edges() {
        let doc = json::parse(
            r#"{
                "@type": "spo:Workflow",
                "@graph": [
                    {"@id": "step/b", "operator": "code/transport_step"},
                    {
                        "@id": "step/a",
                        "operator": "code/equilibrium",
                        "spo:flows_to": {
                            "@id": "step/b",
                            "@annotation": {"from_port": "equilibrium", "to_port": "equilibrium"}
                        }
                    }
                ]
            }"#,
        )
        .unwrap();
        let steps = workflow_steps_of(&doc).unwrap().expect("workflow steps");
        let ids: Vec<&str> = steps
            .iter()
            .map(|s| s.get("@id").and_then(Node::as_str).unwrap())
            .collect();
        assert_eq!(ids, vec!["step/a", "step/b"]);

        let legacy = json::parse(r#"{"$nodes":[],"$edges":[]}"#).unwrap();
        assert!(workflow_steps_of(&legacy).unwrap_err().0.contains("legacy"));
    }
}
