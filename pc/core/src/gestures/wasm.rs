//! Guest memory contains one PHN1-derived frame, never the gaze ray or host handles.
use super::{Kind, MAX_OUTPUTS, Manifest, Signal};
use psvrp_protocol::{Hands, Pose};
use wasmi::{
    CompilationMode, Config, Engine, Linker, Memory, Module, Store, StoreLimits,
    StoreLimitsBuilder, TypedFunc,
};

pub const MAX_FILE: usize = 512 * 1024;
const FRAME_SIZE: usize = 1528;
const FRAME_FUEL: u64 = 100_000;

pub fn frame(hands: &Hands, pose: &Pose, reset: bool) -> [u8; FRAME_SIZE] {
    let mut data = [0; FRAME_SIZE];
    data[..8].copy_from_slice(&hands.pose_id.to_le_bytes());
    data[8..16].copy_from_slice(&hands.sample_ns.to_le_bytes());
    for (dst, x) in data[16..48]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pose.values)
    {
        dst.copy_from_slice(&x.to_le_bytes());
    }
    data[48] = u8::from(reset);
    for (dst, side) in data[56..]
        .as_chunks_mut::<736>()
        .0
        .iter_mut()
        .zip(&hands.hands)
    {
        dst[..4].copy_from_slice(&side.valid.to_le_bytes());
        dst[4..8].copy_from_slice(&side.strength.to_le_bytes());
        for (word, value) in dst[8..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(side.joints.iter().flatten())
        {
            word.copy_from_slice(&value.to_le_bytes());
        }
    }
    data
}

pub struct Processor {
    store: Store<StoreLimits>,
    memory: Memory,
    input: usize,
    process: TypedFunc<(), u32>,
    settings: Option<usize>,
}

impl Processor {
    #[cfg(test)]
    pub(super) fn invalidate_frame_for_test(&mut self) {
        self.input = self.memory.data_size(&self.store);
    }

    pub fn load(bytes: &[u8]) -> Result<(Manifest, Self), String> {
        if bytes.len() > MAX_FILE || !bytes.starts_with(b"\0asm") {
            return Err("请选择不超过 512 KiB 的 Wasm 二进制文件。".into());
        }
        let mut config = Config::default();
        config
            .consume_fuel(true)
            .compilation_mode(CompilationMode::Eager);
        let engine = Engine::new(&config);
        let module =
            Module::new(&engine, bytes).map_err(|_| "Wasm 文件无效或使用了不支持的指令。")?;
        if module.imports().next().is_some() {
            return Err("手势模块不能导入外部函数或资源。".into());
        }
        let limits = StoreLimitsBuilder::new()
            .instances(1)
            .tables(1)
            .memories(1)
            .memory_size(4 * 1024 * 1024)
            .table_elements(1024)
            .build();
        let mut store = Store::new(&engine, limits);
        store.limiter(|limits| limits);
        store
            .set_fuel(FRAME_FUEL)
            .map_err(|_| "无法设置执行预算。")?;
        let instance = Linker::new(&engine)
            .instantiate_and_start(&mut store, &module)
            .map_err(|_| "手势模块初始化失败或超出资源限制。")?;
        let memory = instance
            .get_memory(&store, "memory")
            .ok_or("缺少导出的 memory。")?;
        let export = |name| {
            instance
                .get_typed_func::<(), u32>(&store, name)
                .map_err(|_| format!("缺少有效的 {name} 导出。"))
        };
        let metadata = export("psvrp_metadata")?;
        let frame = export("psvrp_frame")?;
        let process = export("psvrp_process")?;
        let start = metadata
            .call(&mut store, ())
            .map_err(|_| "无法读取模块声明。")? as usize;
        let data = memory
            .data(&store)
            .get(start..)
            .ok_or("模块声明地址无效。")?;
        let end = data
            .iter()
            .take(8192)
            .position(|&v| v == 0)
            .ok_or("模块声明过长或缺少结尾。")?;
        let manifest: Manifest =
            serde_json::from_slice(&data[..end]).map_err(|_| "手势模块的输出声明无效。")?;
        manifest.validate()?;
        let input = frame
            .call(&mut store, ())
            .map_err(|_| "无法读取输入地址。")? as usize;
        if input + FRAME_SIZE + manifest.inputs.len() * 32 > memory.data_size(&store) {
            return Err("手势模块的输入缓冲区越界。".into());
        }
        let settings = if manifest.settings.is_empty() {
            None
        } else {
            let offset = instance
                .get_typed_func::<(), u32>(&store, "psvrp_settings")
                .map_err(|_| "声明设置的模块须导出 psvrp_settings。")?
                .call(&mut store, ())
                .map_err(|_| "无法读取设置地址。")? as usize;
            if offset + manifest.settings.len() * 4 > memory.data_size(&store) {
                return Err("手势设置越界。".into());
            }
            Some(offset)
        };
        Ok((
            manifest,
            Self {
                store,
                memory,
                input,
                process,
                settings,
            },
        ))
    }

    pub fn configure(&mut self, values: &[f32]) -> Result<(), String> {
        if let Some(start) = self.settings {
            for (i, v) in values.iter().enumerate() {
                self.memory
                    .write(&mut self.store, start + 4 * i, &v.to_le_bytes())
                    .map_err(|_| "无法写入模块设置。")?;
            }
        }
        Ok(())
    }
    pub fn run(
        &mut self,
        data: &[u8; FRAME_SIZE],
        manifest: &Manifest,
        ports: &[Signal; MAX_OUTPUTS],
    ) -> Result<[Signal; MAX_OUTPUTS], &'static str> {
        self.store
            .set_fuel(FRAME_FUEL)
            .map_err(|_| "执行预算不可用")?;
        self.memory
            .write(&mut self.store, self.input, data)
            .map_err(|_| "输入地址越界")?;
        for (i, port) in ports.iter().take(manifest.inputs.len()).enumerate() {
            let mut bytes = [0; 32];
            bytes[0] = u8::from(port.active);
            for (dst, v) in bytes[4..]
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(port.values)
            {
                dst.copy_from_slice(&v.to_le_bytes());
            }
            self.memory
                .write(&mut self.store, self.input + FRAME_SIZE + i * 32, &bytes)
                .map_err(|_| "输入端口越界")?;
        }
        let offset = self
            .process
            .call(&mut self.store, ())
            .map_err(|_| "执行出错或超出每帧预算")? as usize;
        let stride = 32;
        let bytes = self
            .memory
            .data(&self.store)
            .get(offset..offset + manifest.outputs.len() * stride)
            .ok_or("输出地址越界")?;
        let mut result = [Signal::default(); MAX_OUTPUTS];
        for ((slot, output), chunk) in result
            .iter_mut()
            .zip(&manifest.outputs)
            .zip(bytes.chunks_exact(stride))
        {
            let active = u32::from_le_bytes(chunk[..4].try_into().unwrap());
            let mut values = [0.; 7];
            for (v, b) in values.iter_mut().zip(chunk[4..].as_chunks::<4>().0.iter()) {
                *v = f32::from_le_bytes(*b);
            }
            *slot = check(output.kind, active, values)?;
        }
        Ok(result)
    }
}

fn check(kind: Kind, active: u32, v: [f32; 7]) -> Result<Signal, &'static str> {
    let valid = match kind {
        Kind::Button => v[0] == 1. && v[1..] == [0.; 6],
        Kind::Trigger => (0.0..=1.).contains(&v[0]) && v[1..] == [0.; 6],
        Kind::Joystick | Kind::Trackpad => {
            v[0].abs() <= 1.
                && v[1].abs() <= 1.
                && v[3..] == [0.; 4]
                && (v[2] == 0. || (kind == Kind::Trackpad && v[2] == 1.))
        }
        Kind::Pinch => {
            matches!(v[0], 0. | 1.)
                && matches!(v[1], 0. | 1.)
                && (0.0..=1.).contains(&v[2])
                && v[3].abs() <= 1.
                && v[4].abs() <= 1.
                && v[5..] == [0.; 2]
        }
        Kind::Pose => {
            v[..3].iter().all(|x| x.abs() <= 1000.)
                && (0.98..=1.02).contains(&v[3..].iter().map(|x| x * x).sum::<f32>())
        }
    };
    if (active == 0 && v == [0.; 7]) || (active == 1 && valid) {
        Ok(Signal {
            active: active == 1,
            values: v,
        })
    } else {
        Err("输出不符合声明")
    }
}

#[cfg(test)]
#[test]
fn reject_nonfinite_and_malformed_signals() {
    for k in [
        Kind::Button,
        Kind::Trigger,
        Kind::Joystick,
        Kind::Trackpad,
        Kind::Pose,
        Kind::Pinch,
    ] {
        for i in 0..7 {
            let mut v = [0.; 7];
            v[i] = f32::NAN;
            assert!(check(k, 1, v).is_err());
        }
        assert!(check(k, 2, [0.; 7]).is_err());
    }
    assert!(check(Kind::Pose, 1, [0.; 7]).is_err());
    assert!(check(Kind::Trigger, 1, [-0.1, 0., 0., 0., 0., 0., 0.]).is_err());
}
