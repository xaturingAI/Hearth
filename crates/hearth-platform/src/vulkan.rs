//! Vulkan devices, read through the system loader (`libvulkan.so.1`,
//! loaded at runtime: no build-time Vulkan dependency).

use ash::vk;
use std::ffi::CStr;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    pub name: String,
    pub kind: &'static str,
    pub api_version: String,
}

#[derive(Debug, thiserror::Error)]
pub enum VulkanError {
    #[error("Vulkan loader not found: {0}")]
    Loader(String),
    #[error("Vulkan call failed: {0}")]
    Call(vk::Result),
}

fn kind(t: vk::PhysicalDeviceType) -> &'static str {
    match t {
        vk::PhysicalDeviceType::DISCRETE_GPU => "discrete",
        vk::PhysicalDeviceType::INTEGRATED_GPU => "integrated",
        vk::PhysicalDeviceType::VIRTUAL_GPU => "virtual",
        vk::PhysicalDeviceType::CPU => "cpu (software)",
        _ => "other",
    }
}

/// Lists physical devices. Creates and destroys a minimal instance.
pub fn devices() -> Result<Vec<GpuInfo>, VulkanError> {
    // SAFETY: loads the system Vulkan loader; ash checks the symbols.
    let entry = unsafe { ash::Entry::load() }.map_err(|e| VulkanError::Loader(e.to_string()))?;
    let app = vk::ApplicationInfo::default().api_version(vk::API_VERSION_1_1);
    let info = vk::InstanceCreateInfo::default().application_info(&app);
    // SAFETY: valid create info; the instance is destroyed below.
    let instance = unsafe { entry.create_instance(&info, None) }.map_err(VulkanError::Call)?;
    let result = (|| {
        let phys = unsafe { instance.enumerate_physical_devices() }.map_err(VulkanError::Call)?;
        Ok(phys
            .into_iter()
            .map(|p| {
                let props = unsafe { instance.get_physical_device_properties(p) };
                let name = unsafe { CStr::from_ptr(props.device_name.as_ptr()) }.to_string_lossy().into_owned();
                let v = props.api_version;
                GpuInfo {
                    name,
                    kind: kind(props.device_type),
                    api_version: format!(
                        "{}.{}.{}",
                        vk::api_version_major(v),
                        vk::api_version_minor(v),
                        vk::api_version_patch(v)
                    ),
                }
            })
            .collect())
    })();
    // SAFETY: no objects derived from the instance outlive this point.
    unsafe { instance.destroy_instance(None) };
    result
}
