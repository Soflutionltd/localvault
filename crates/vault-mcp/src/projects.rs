use serde_json::{Value, json};

pub fn schemas() -> [Value; 2] {
    [("project_actions","List configured actions for a vault, optionally restricted to one project. No keys or targets are returned."),
     ("run_project_action","Perform one configured project action. Only a completion flag is returned. Never retry automatically.")].map(|(name,description)|{
        let mut properties=json!({"vault_id":{"type":"string","format":"uuid"},"project":{"type":"string","minLength":1,"maxLength":80}});
        let mut required=vec!["vault_id"];
        if name=="run_project_action" {
            properties["action"]=json!({"type":"string","minLength":1,"maxLength":80});
            required.extend(["project","action"]);
        }
        json!({"name":name,"description":description,"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
    })
}

pub fn request(name: &str, args: &Value) -> Result<Value, String> {
    let run = name == "run_project_action";
    let fields = args.as_object().ok_or("Expected project arguments")?;
    for (field, value) in fields {
        if !(matches!(field.as_str(), "vault_id" | "project") || (run && field == "action"))
            || !value
                .as_str()
                .is_some_and(|s| !s.trim().is_empty() && s.len() <= 80)
        {
            return Err("Invalid project arguments".into());
        }
    }
    if !fields.contains_key("vault_id")
        || (run && !(fields.contains_key("project") && fields.contains_key("action")))
    {
        return Err("Missing project arguments".into());
    }
    Ok(
        json!({"id":1,"client":"mcp","cmd":if run {"project_run"} else {"project_list"},
        "vault_id":args["vault_id"],"project":args["project"],"action":args["action"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_named_action_can_cross_the_bridge() {
        let args = json!({"vault_id":"id","project":"app","action":"test"});
        assert_eq!(
            request("run_project_action", &args).unwrap()["cmd"],
            "project_run"
        );
        for key in [
            "agent",
            "url",
            "body",
            "command",
            "profile",
            "proof",
            "headers",
            "_ipc_peer_key",
            "secret",
        ] {
            let mut other = args.clone();
            other[key] = json!("override");
            assert!(request("run_project_action", &other).is_err());
        }
    }
}
