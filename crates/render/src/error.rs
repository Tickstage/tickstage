use std::fmt;

/// 渲染与编码的统一错误。所有公开 API 只返回该类型，不 panic。
#[derive(Debug)]
pub enum RenderError {
    /// 没有可用 GPU 适配器（无 GPU、驱动缺失或被沙箱屏蔽）。
    NoAdapter,
    /// 申请 GPU 设备失败。
    RequestDevice(String),
    /// 参数不合法（尺寸、相机、网格、纹理数据长度等）。
    InvalidInput(String),
    /// 帧引用了不存在或已释放的纹理。
    UnknownTexture(u32),
    /// 帧引用了不存在或已释放的网格。
    UnknownMesh(u32),
    /// wgpu 校验错误或设备错误。
    Gpu(String),
    /// 读回像素失败。
    Readback(String),
    Io(std::io::Error),
    Png(String),
    /// 找不到 ffmpeg 可执行文件。
    FfmpegNotFound(String),
    /// 所请求的编码器不可用（未编译进 ffmpeg 或探测失败）。
    EncoderUnavailable(String),
    /// ffmpeg 运行失败，附 stderr 尾部。
    Ffmpeg {
        message: String,
        stderr: String,
    },
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAdapter => write!(f, "没有可用的 GPU 适配器"),
            Self::RequestDevice(e) => write!(f, "申请 GPU 设备失败: {e}"),
            Self::InvalidInput(e) => write!(f, "参数无效: {e}"),
            Self::UnknownTexture(id) => write!(f, "未知或已释放的纹理 id {id}"),
            Self::UnknownMesh(id) => write!(f, "未知或已释放的网格 id {id}"),
            Self::Gpu(e) => write!(f, "GPU 错误: {e}"),
            Self::Readback(e) => write!(f, "读回帧失败: {e}"),
            Self::Io(e) => write!(f, "IO 错误: {e}"),
            Self::Png(e) => write!(f, "PNG 错误: {e}"),
            Self::FfmpegNotFound(e) => write!(f, "找不到 ffmpeg: {e}"),
            Self::EncoderUnavailable(e) => write!(f, "视频编码器不可用: {e}"),
            Self::Ffmpeg { message, stderr } => {
                write!(f, "ffmpeg 失败: {message}")?;
                if !stderr.trim().is_empty() {
                    write!(f, "\n--- ffmpeg stderr ---\n{}", stderr.trim_end())?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for RenderError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

pub type Result<T, E = RenderError> = std::result::Result<T, E>;
