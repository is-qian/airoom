use super::*;

impl PluginHost {
    pub fn cancel_workspace(&self, ws: &str) {
        for (id, method) in [("terminal", "close")] {
            if self.slot(id).unwrap().lock().is_ok_and(|g| g.is_some()) {
                let _ = self.call::<Value>(id, method, json!({"workspace":ws}));
            }
        }
    }
}
