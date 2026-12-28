//! Dynamic OpenCL 1.2 GPU backend supporting NVIDIA, AMD, and Intel GPUs in one binary.
//! Loads `libOpenCL.so.1` / `libOpenCL.so` / `OpenCL.dll` at runtime with zero compile-time SDK dependency.

use std::ffi::{c_char, c_void, CStr, CString};
use std::ptr;

use anyhow::{anyhow, Result};
use cura_pouw::ProteinTarget;
use libloading::Library;

const CL_SUCCESS: i32 = 0;
const CL_DEVICE_TYPE_GPU: u64 = 1 << 2;
const CL_PLATFORM_NAME: u32 = 0x0902;
const CL_PLATFORM_VENDOR: u32 = 0x0903;
const CL_DEVICE_NAME: u32 = 0x102B;
const CL_DEVICE_VENDOR: u32 = 0x102C;
const CL_DEVICE_GLOBAL_MEM_SIZE: u32 = 0x101F;
const CL_DEVICE_MAX_COMPUTE_UNITS: u32 = 0x1002;
const CL_PROGRAM_BUILD_LOG: u32 = 0x1183;
const CL_MEM_READ_WRITE: u64 = 1 << 0;
const CL_MEM_READ_ONLY: u64 = 1 << 2;
const CL_MEM_COPY_HOST_PTR: u64 = 1 << 5;
const CL_TRUE: u32 = 1;

const KERNEL_SRC: &str = include_str!("kernels/molhash_v1.cl");
const KERNEL_V3_SRC: &str = include_str!("kernels/molhash_v3.cl");

type ClPlatformId = *mut c_void;
type ClDeviceId = *mut c_void;
type ClContext = *mut c_void;
type ClCommandQueue = *mut c_void;
type ClProgram = *mut c_void;
type ClKernel = *mut c_void;
type ClMem = *mut c_void;

#[derive(Debug, Clone)]
pub struct GpuDeviceInfo {
    pub index: usize,
    pub vendor: String,
    pub name: String,
    pub platform: String,
    pub vram_mib: u64,
    pub compute_units: u32,
    platform_id: usize,
    device_id: usize,
}

#[allow(non_snake_case)]
struct ClApi {
    _lib: Library,
    clGetPlatformIDs: unsafe extern "C" fn(u32, *mut ClPlatformId, *mut u32) -> i32,
    clGetPlatformInfo: unsafe extern "C" fn(ClPlatformId, u32, usize, *mut c_void, *mut usize) -> i32,
    clGetDeviceIDs: unsafe extern "C" fn(ClPlatformId, u64, u32, *mut ClDeviceId, *mut u32) -> i32,
    clGetDeviceInfo: unsafe extern "C" fn(ClDeviceId, u32, usize, *mut c_void, *mut usize) -> i32,
    clCreateContext: unsafe extern "C" fn(*const isize, u32, *const ClDeviceId, *const c_void, *mut c_void, *mut i32) -> ClContext,
    clCreateCommandQueue: unsafe extern "C" fn(ClContext, ClDeviceId, u64, *mut i32) -> ClCommandQueue,
    clCreateProgramWithSource: unsafe extern "C" fn(ClContext, u32, *const *const c_char, *const usize, *mut i32) -> ClProgram,
    clBuildProgram: unsafe extern "C" fn(ClProgram, u32, *const ClDeviceId, *const c_char, *const c_void, *mut c_void) -> i32,
    clGetProgramBuildInfo: unsafe extern "C" fn(ClProgram, ClDeviceId, u32, usize, *mut c_void, *mut usize) -> i32,
    clCreateKernel: unsafe extern "C" fn(ClProgram, *const c_char, *mut i32) -> ClKernel,
    clCreateBuffer: unsafe extern "C" fn(ClContext, u64, usize, *mut c_void, *mut i32) -> ClMem,
    clSetKernelArg: unsafe extern "C" fn(ClKernel, u32, usize, *const c_void) -> i32,
    clEnqueueNDRangeKernel: unsafe extern "C" fn(ClCommandQueue, ClKernel, u32, *const usize, *const usize, *const usize, u32, *const c_void, *mut c_void) -> i32,
    clEnqueueWriteBuffer: unsafe extern "C" fn(ClCommandQueue, ClMem, u32, usize, usize, *const c_void, u32, *const c_void, *mut c_void) -> i32,
    clEnqueueReadBuffer: unsafe extern "C" fn(ClCommandQueue, ClMem, u32, usize, usize, *mut c_void, u32, *const c_void, *mut c_void) -> i32,
    clFinish: unsafe extern "C" fn(ClCommandQueue) -> i32,
    clReleaseMemObject: unsafe extern "C" fn(ClMem) -> i32,
    clReleaseKernel: unsafe extern "C" fn(ClKernel) -> i32,
    clReleaseProgram: unsafe extern "C" fn(ClProgram) -> i32,
    clReleaseCommandQueue: unsafe extern "C" fn(ClCommandQueue) -> i32,
    clReleaseContext: unsafe extern "C" fn(ClContext) -> i32,
}

impl ClApi {
    fn load() -> Result<Self> {
        let candidates = if cfg!(windows) {
            vec!["OpenCL.dll"]
        } else if cfg!(target_os = "macos") {
            vec!["/System/Library/Frameworks/OpenCL.framework/OpenCL"]
        } else {
            vec!["libOpenCL.so.1", "libOpenCL.so"]
        };
        let mut last_err = None;
        let mut lib = None;
        for name in candidates {
            match unsafe { Library::new(name) } {
                Ok(l) => { lib = Some(l); break; }
                Err(e) => last_err = Some(e),
            }
        }
        let lib = lib.ok_or_else(|| anyhow!("OpenCL runtime not found ({:?})", last_err))?;
        unsafe {
            macro_rules! sym {
                ($n:ident) => {
                    *lib.get(concat!(stringify!($n), "\0").as_bytes())
                        .map_err(|e| anyhow!("missing OpenCL symbol {}: {e}", stringify!($n)))?
                };
            }
            Ok(Self {
                clGetPlatformIDs: sym!(clGetPlatformIDs),
                clGetPlatformInfo: sym!(clGetPlatformInfo),
                clGetDeviceIDs: sym!(clGetDeviceIDs),
                clGetDeviceInfo: sym!(clGetDeviceInfo),
                clCreateContext: sym!(clCreateContext),
                clCreateCommandQueue: sym!(clCreateCommandQueue),
                clCreateProgramWithSource: sym!(clCreateProgramWithSource),
                clBuildProgram: sym!(clBuildProgram),
                clGetProgramBuildInfo: sym!(clGetProgramBuildInfo),
                clCreateKernel: sym!(clCreateKernel),
                clCreateBuffer: sym!(clCreateBuffer),
                clSetKernelArg: sym!(clSetKernelArg),
                clEnqueueNDRangeKernel: sym!(clEnqueueNDRangeKernel),
                clEnqueueWriteBuffer: sym!(clEnqueueWriteBuffer),
                clEnqueueReadBuffer: sym!(clEnqueueReadBuffer),
                clFinish: sym!(clFinish),
                clReleaseMemObject: sym!(clReleaseMemObject),
                clReleaseKernel: sym!(clReleaseKernel),
                clReleaseProgram: sym!(clReleaseProgram),
                clReleaseCommandQueue: sym!(clReleaseCommandQueue),
                clReleaseContext: sym!(clReleaseContext),
                _lib: lib,
            })
        }
    }

    fn platform_str(&self, p: ClPlatformId, param: u32) -> String {
        let mut buf = [0u8; 256];
        let mut len = 0usize;
        unsafe {
            (self.clGetPlatformInfo)(p, param, buf.len(), buf.as_mut_ptr() as *mut c_void, &mut len);
        }
        CStr::from_bytes_until_nul(&buf).map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default()
    }

    fn device_str(&self, d: ClDeviceId, param: u32) -> String {
        let mut buf = [0u8; 256];
        let mut len = 0usize;
        unsafe {
            (self.clGetDeviceInfo)(d, param, buf.len(), buf.as_mut_ptr() as *mut c_void, &mut len);
        }
        CStr::from_bytes_until_nul(&buf).map(|s| s.to_string_lossy().trim().to_string()).unwrap_or_default()
    }
}

pub fn list_opencl_gpus() -> Result<Vec<GpuDeviceInfo>> {
    let api = ClApi::load()?;
    let mut n_plat = 0u32;
    let err = unsafe { (api.clGetPlatformIDs)(0, ptr::null_mut(), &mut n_plat) };
    if err != CL_SUCCESS || n_plat == 0 {
        return Ok(vec![]);
    }
    let mut plats = vec![ptr::null_mut(); n_plat as usize];
    unsafe { (api.clGetPlatformIDs)(n_plat, plats.as_mut_ptr(), &mut n_plat) };

    let mut out = Vec::new();
    for p in plats {
        let plat_name = api.platform_str(p, CL_PLATFORM_NAME);
        let plat_vendor = api.platform_str(p, CL_PLATFORM_VENDOR);
        let mut n_dev = 0u32;
        let derr = unsafe { (api.clGetDeviceIDs)(p, CL_DEVICE_TYPE_GPU, 0, ptr::null_mut(), &mut n_dev) };
        if derr != CL_SUCCESS || n_dev == 0 {
            continue;
        }
        let mut devs = vec![ptr::null_mut(); n_dev as usize];
        unsafe { (api.clGetDeviceIDs)(p, CL_DEVICE_TYPE_GPU, n_dev, devs.as_mut_ptr(), &mut n_dev) };
        for d in devs {
            let name = api.device_str(d, CL_DEVICE_NAME);
            let vendor = api.device_str(d, CL_DEVICE_VENDOR);
            let mut mem = 0u64;
            let mut cus = 0u32;
            unsafe {
                (api.clGetDeviceInfo)(d, CL_DEVICE_GLOBAL_MEM_SIZE, 8, &mut mem as *mut _ as *mut c_void, ptr::null_mut());
                (api.clGetDeviceInfo)(d, CL_DEVICE_MAX_COMPUTE_UNITS, 4, &mut cus as *mut _ as *mut c_void, ptr::null_mut());
            }
            let idx = out.len();
            out.push(GpuDeviceInfo {
                index: idx,
                vendor: if vendor.is_empty() { plat_vendor.clone() } else { vendor },
                name,
                platform: plat_name.clone(),
                vram_mib: mem / (1024 * 1024),
                compute_units: cus,
                platform_id: p as usize,
                device_id: d as usize,
            });
        }
    }
    Ok(out)
}

pub struct OpenClWorker {
    api: ClApi,
    pub info: GpuDeviceInfo,
    ctx: ClContext,
    queue: ClCommandQueue,
    program: ClProgram,
    kernel: ClKernel,
    program_v3: ClProgram,
    kernel_v3: ClKernel,
    buf_prefix: ClMem,
    buf_pocket: ClMem,
    buf_target: ClMem,
    buf_flag: ClMem,
    buf_nonce: ClMem,
    buf_aff: ClMem,
    buf_proof: ClMem,
}

unsafe impl Send for OpenClWorker {}
unsafe impl Sync for OpenClWorker {}

impl OpenClWorker {
    pub fn new(info: GpuDeviceInfo) -> Result<Self> {
        let api = ClApi::load()?;
        let dev = info.device_id as ClDeviceId;
        let _plat = info.platform_id as ClPlatformId;
        let mut err = 0i32;

        let ctx = unsafe { (api.clCreateContext)(ptr::null(), 1, &dev, ptr::null(), ptr::null_mut(), &mut err) };
        if err != CL_SUCCESS || ctx.is_null() {
            return Err(anyhow!("clCreateContext failed ({err})"));
        }
        let queue = unsafe { (api.clCreateCommandQueue)(ctx, dev, 0, &mut err) };
        if err != CL_SUCCESS || queue.is_null() {
            return Err(anyhow!("clCreateCommandQueue failed ({err})"));
        }
        let src_ptr = KERNEL_SRC.as_ptr() as *const c_char;
        let src_len = KERNEL_SRC.len();
        let program = unsafe { (api.clCreateProgramWithSource)(ctx, 1, &src_ptr, &src_len, &mut err) };
        if err != CL_SUCCESS || program.is_null() {
            return Err(anyhow!("clCreateProgramWithSource failed ({err})"));
        }
        let build_opts = CString::new("-cl-std=CL1.2").unwrap();
        let berr = unsafe { (api.clBuildProgram)(program, 1, &dev, build_opts.as_ptr(), ptr::null(), ptr::null_mut()) };
        if berr != CL_SUCCESS {
            let mut log_len = 0usize;
            unsafe { (api.clGetProgramBuildInfo)(program, dev, CL_PROGRAM_BUILD_LOG, 0, ptr::null_mut(), &mut log_len) };
            let mut log = vec![0u8; log_len.max(1)];
            unsafe { (api.clGetProgramBuildInfo)(program, dev, CL_PROGRAM_BUILD_LOG, log.len(), log.as_mut_ptr() as *mut c_void, ptr::null_mut()) };
            return Err(anyhow!(
                "OpenCL build failed ({berr}) on {}: {}",
                info.name,
                String::from_utf8_lossy(&log)
            ));
        }
        let kname = CString::new("molhash_v1_search").unwrap();
        let kernel = unsafe { (api.clCreateKernel)(program, kname.as_ptr(), &mut err) };
        if err != CL_SUCCESS || kernel.is_null() {
            return Err(anyhow!("clCreateKernel failed ({err})"));
        }

        let src_v3_ptr = KERNEL_V3_SRC.as_ptr() as *const i8;
        let src_v3_len = KERNEL_V3_SRC.len();
        let program_v3 = unsafe { (api.clCreateProgramWithSource)(ctx, 1, &src_v3_ptr, &src_v3_len, &mut err) };
        if err != CL_SUCCESS || program_v3.is_null() {
            return Err(anyhow!("clCreateProgramWithSource(v3) failed ({err})"));
        }
        let berr3 = unsafe { (api.clBuildProgram)(program_v3, 1, &dev, build_opts.as_ptr(), ptr::null(), ptr::null_mut()) };
        if berr3 != CL_SUCCESS {
            let mut log_len = 0usize;
            unsafe { (api.clGetProgramBuildInfo)(program_v3, dev, CL_PROGRAM_BUILD_LOG, 0, ptr::null_mut(), &mut log_len) };
            let mut log = vec![0u8; log_len.max(1)];
            unsafe { (api.clGetProgramBuildInfo)(program_v3, dev, CL_PROGRAM_BUILD_LOG, log.len(), log.as_mut_ptr() as *mut c_void, ptr::null_mut()) };
            return Err(anyhow!("OpenCL V3 build failed ({berr3}) on {}: {}", info.name, String::from_utf8_lossy(&log)));
        }
        let kname3 = CString::new("molhash_v3_search").unwrap();
        let kernel_v3 = unsafe { (api.clCreateKernel)(program_v3, kname3.as_ptr(), &mut err) };
        if err != CL_SUCCESS || kernel_v3.is_null() {
            return Err(anyhow!("clCreateKernel(v3) failed ({err})"));
        }

        let mk_buf = |flags: u64, size: usize| -> Result<ClMem> {
            let mut e = 0i32;
            let m = unsafe { (api.clCreateBuffer)(ctx, flags, size, ptr::null_mut(), &mut e) };
            if e != CL_SUCCESS || m.is_null() {
                return Err(anyhow!("clCreateBuffer({size}) failed ({e})"));
            }
            Ok(m)
        };

        let buf_prefix = mk_buf(CL_MEM_READ_ONLY, 512)?;
        let buf_pocket = mk_buf(CL_MEM_READ_ONLY, 64 * 4 * 4)?;
        let buf_target = mk_buf(CL_MEM_READ_ONLY, 32)?;
        let buf_flag = mk_buf(CL_MEM_READ_WRITE, 4)?;
        let buf_nonce = mk_buf(CL_MEM_READ_WRITE, 8)?;
        let buf_aff = mk_buf(CL_MEM_READ_WRITE, 4)?;
        let buf_proof = mk_buf(CL_MEM_READ_WRITE, 32)?;

        Ok(Self {
            api,
            info,
            ctx,
            queue,
            program,
            kernel,
            program_v3,
            kernel_v3,
            buf_prefix,
            buf_pocket,
            buf_target,
            buf_flag,
            buf_nonce,
            buf_aff,
            buf_proof,
        })
    }

    /// Run a batch of `count` nonces on the GPU. Returns `Some((nonce, affinity, proof_hash))` on hit.
    pub fn search_batch(
        &self,
        header_prefix: &[u8],
        target: &ProteinTarget,
        share_target: &[u8; 32],
        start_nonce: u64,
        count: u32,
        use_v3: bool,
    ) -> Result<Option<(u64, i32, [u8; 32])>> {
        let active_kernel = if use_v3 { self.kernel_v3 } else { self.kernel };
        let mut combined = Vec::with_capacity(header_prefix.len() + target.target_id.len());
        combined.extend_from_slice(header_prefix);
        combined.extend_from_slice(target.target_id.as_bytes());
        if combined.len() > 280 {
            return Err(anyhow!("header prefix too large for single-chunk kernel"));
        }

        let mut pocket_xyzk = [0i32; 64 * 4];
        for (i, a) in target.pocket_atoms.iter().take(64).enumerate() {
            pocket_xyzk[i * 4] = a.x;
            pocket_xyzk[i * 4 + 1] = a.y;
            pocket_xyzk[i * 4 + 2] = a.z;
            pocket_xyzk[i * 4 + 3] = a.kind as i32;
        }
        let zero_flag = 0u32;

        unsafe {
            (self.api.clEnqueueWriteBuffer)(self.queue, self.buf_prefix, CL_TRUE, 0, combined.len(), combined.as_ptr() as *const c_void, 0, ptr::null(), ptr::null_mut());
            (self.api.clEnqueueWriteBuffer)(self.queue, self.buf_pocket, CL_TRUE, 0, pocket_xyzk.len() * 4, pocket_xyzk.as_ptr() as *const c_void, 0, ptr::null(), ptr::null_mut());
            (self.api.clEnqueueWriteBuffer)(self.queue, self.buf_target, CL_TRUE, 0, 32, share_target.as_ptr() as *const c_void, 0, ptr::null(), ptr::null_mut());
            (self.api.clEnqueueWriteBuffer)(self.queue, self.buf_flag, CL_TRUE, 0, 4, &zero_flag as *const _ as *const c_void, 0, ptr::null(), ptr::null_mut());

            let plen = header_prefix.len() as u32;
            let tlen = target.target_id.len() as u32;
            let min_aff = target.min_affinity_mkcal;

            macro_rules! set_arg {
                ($idx:expr, $val:expr) => {{
                    let e = (self.api.clSetKernelArg)(active_kernel, $idx, std::mem::size_of_val(&$val), &$val as *const _ as *const c_void);
                    if e != CL_SUCCESS { return Err(anyhow!("clSetKernelArg({}) failed ({e})", $idx)); }
                }};
            }

            set_arg!(0, self.buf_prefix);
            set_arg!(1, plen);
            set_arg!(2, tlen);
            set_arg!(3, self.buf_pocket);
            set_arg!(4, self.buf_target);
            set_arg!(5, min_aff);
            set_arg!(6, start_nonce);
            set_arg!(7, count);
            set_arg!(8, self.buf_flag);
            set_arg!(9, self.buf_nonce);
            set_arg!(10, self.buf_aff);
            set_arg!(11, self.buf_proof);

            let local: usize = 128;
            let global: usize = ((count as usize) + local - 1) / local * local;
            let e = (self.api.clEnqueueNDRangeKernel)(
                self.queue,
                active_kernel,
                1,
                ptr::null(),
                &global,
                &local,
                0,
                ptr::null(),
                ptr::null_mut(),
            );
            if e != CL_SUCCESS {
                return Err(anyhow!("clEnqueueNDRangeKernel failed ({e})"));
            }
            (self.api.clFinish)(self.queue);

            let mut flag = 0u32;
            (self.api.clEnqueueReadBuffer)(self.queue, self.buf_flag, CL_TRUE, 0, 4, &mut flag as *mut _ as *mut c_void, 0, ptr::null(), ptr::null_mut());
            if flag != 0 {
                let mut nonce = 0u64;
                let mut aff = 0i32;
                let mut proof = [0u8; 32];
                (self.api.clEnqueueReadBuffer)(self.queue, self.buf_nonce, CL_TRUE, 0, 8, &mut nonce as *mut _ as *mut c_void, 0, ptr::null(), ptr::null_mut());
                (self.api.clEnqueueReadBuffer)(self.queue, self.buf_aff, CL_TRUE, 0, 4, &mut aff as *mut _ as *mut c_void, 0, ptr::null(), ptr::null_mut());
                (self.api.clEnqueueReadBuffer)(self.queue, self.buf_proof, CL_TRUE, 0, 32, proof.as_mut_ptr() as *mut c_void, 0, ptr::null(), ptr::null_mut());
                return Ok(Some((nonce, aff, proof)));
            }
        }
        Ok(None)
    }
}

impl Drop for OpenClWorker {
    fn drop(&mut self) {
        unsafe {
            (self.api.clReleaseMemObject)(self.buf_prefix);
            (self.api.clReleaseMemObject)(self.buf_pocket);
            (self.api.clReleaseMemObject)(self.buf_target);
            (self.api.clReleaseMemObject)(self.buf_flag);
            (self.api.clReleaseMemObject)(self.buf_nonce);
            (self.api.clReleaseMemObject)(self.buf_aff);
            (self.api.clReleaseMemObject)(self.buf_proof);
            (self.api.clReleaseKernel)(self.kernel_v3);
            (self.api.clReleaseProgram)(self.program_v3);
            (self.api.clReleaseKernel)(self.kernel);
            (self.api.clReleaseProgram)(self.program);
            (self.api.clReleaseCommandQueue)(self.queue);
            (self.api.clReleaseContext)(self.ctx);
        }
    }
}
