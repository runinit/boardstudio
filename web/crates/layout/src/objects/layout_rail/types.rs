use crate::runtime::Runtime;
pub use boardstudio_web_layout_core::layout_rail_tool::{
    LayoutTransformTool, ToolActivation, activate_transform_tool,
};
use std::rc::Rc;

#[derive(Clone)]
pub struct LayoutTransformRuntime(pub Rc<Runtime>);
impl PartialEq for LayoutTransformRuntime {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}
