#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod ort_npu;
mod policy;
mod benchmark;

use ort_npu::{NpuFlowEngine, ENC_H, ENC_W, FLOW_H, FLOW_W};
use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::core::{s, w, Interface, PCSTR, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, COLORREF, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT,
    POINT, WPARAM,
};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, CreateWaitableTimerExW, GetCurrentProcess, GetCurrentThread,
    OpenProcess, QueryFullProcessImageNameW, SetEvent, SetPriorityClass, SetThreadPriority,
    SetWaitableTimer, WaitForMultipleObjects, WaitForSingleObject,
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, HIGH_PRIORITY_CLASS, INFINITE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::HiDpi::{SetProcessDpiAwareness, PROCESS_PER_MONITOR_DPI_AWARE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::Input::XboxController::{
    XInputGetState, XInputSetState, XINPUT_GAMEPAD_A, XINPUT_GAMEPAD_B, XINPUT_GAMEPAD_BACK,
    XINPUT_GAMEPAD_DPAD_DOWN, XINPUT_GAMEPAD_DPAD_LEFT, XINPUT_GAMEPAD_DPAD_RIGHT,
    XINPUT_GAMEPAD_DPAD_UP, XINPUT_GAMEPAD_RIGHT_THUMB, XINPUT_GAMEPAD_START, XINPUT_GAMEPAD_X, XINPUT_STATE,
    XINPUT_VIBRATION,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAYICON: u32 = WM_APP + 1;
const WM_UPDATE_QUIT: u32 = WM_APP + 2;
const IDM_TRAY_UPDATE: usize = 105;
const IDM_TRAY_BENCH: usize = 106;
const IDM_TRAY_REPORTS: usize = 107;
const IDM_TRAY_TOGGLE: usize = 101;
const IDM_TRAY_MENU: usize = 102;
const IDM_TRAY_QUIT: usize = 103;
const IDM_TRAY_BOOT: usize = 104;

static AUTOSTART_STATE: AtomicBool = AtomicBool::new(false);
static USE_BLOCK1: AtomicBool = AtomicBool::new(true);
static LATENCY_MODE: AtomicBool = AtomicBool::new(false);
static ADAPT_QUALITY: AtomicBool = AtomicBool::new(false);
static PENDING_ACTION: AtomicU32 = AtomicU32::new(0); // 1=toggle, 2=2x, 3=3x, 4=quit, 5=split, 6=menu, 7=autostart

const HLSL_SRC: &str = r#"
Texture2D t0 : register(t0);
Texture2D t1 : register(t1);
Texture2D<float4> tFlow : register(t2);
Texture2D<float> tMask : register(t3);
Texture2D td0 : register(t4);
Texture2D td1 : register(t5);
Texture2D<float> tFont : register(t6);
SamplerState samp : register(s0);

cbuffer Params : register(b0) {
    float2 uRes;
    int uMode;
    int uShowFps;
    int uRealFps;
    int uOutFps;
    float uAlpha;
    int uModeIdx; // 0=2X, 1=3X, 2=A72, 3=A90, 4=A120, 5=4X, 6=A60
    int uSplit;
    int uMenuOpen;
    int uMenuSel;
    int uFlags; // bit0=block1, bit1=fg_on, bit3=show_graph, bit4=autostart_on
    int uGenFps;
    int uPredFps;
    int uPredReason;
    int uPredPercent;
    int uBenchPhase;
    int uBenchSeconds;
    int uBenchPad0;
    int uBenchPad1;
    float4 uGraph[16]; // 64 recent frametime samples in ms
};

struct VSOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VSOut vs_main(uint id : SV_VertexID) {
    // Single oversized fullscreen triangle (Draw(3,0)): eliminates diagonal 2x2 quad overshading!
    VSOut o;
    float2 uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    o.uv  = uv;
    return o;
}

float4 ps_downscale(VSOut i) : SV_TARGET {
    // 4-tap box antialiasing filter so thin lines/wires survive downscale to 384x224!
    float2 d = float2(0.25 / 384.0, 0.25 / 224.0);
    float4 c = t0.Sample(samp, i.uv + float2(-d.x, -d.y))
             + t0.Sample(samp, i.uv + float2( d.x, -d.y))
             + t0.Sample(samp, i.uv + float2(-d.x,  d.y))
             + t0.Sample(samp, i.uv + float2( d.x,  d.y));
    return c * 0.25;
}

static const uint GLYPHS[33] = {
    31599u, 29850u, 29671u, 31207u, 18925u, // 0-4
    31183u, 31695u,  9511u, 31727u, 31215u, // 5-9
     4772u,     0u, 23530u, 15083u, 15211u, // / SP A B D
    29391u,  4815u, 31567u, 29847u, 29257u, // E F G I L
    23421u, 23407u, 31599u,  5103u, 31183u, // M N O P S
     9367u, 31597u, 23213u,  1040u,  1488u, // T U X : +
     5393u, 23533u, 23275u                  // > H R
};

bool sample_glyph(int g, int cx, int cy) {
    if (g < 0 || g > 32 || cx < 0 || cx >= 3 || cy < 0 || cy >= 5) return false;
    uint bit = uint(cy * 3 + cx);
    return ((GLYPHS[g] >> bit) & 1u) != 0u;
}

static const int UI_LABELS[160] = {70,82,65,77,69,32,77,85,76,84,73,80,76,73,69,82,32,32,32,32,83,80,76,73,84,32,67,79,77,80,65,82,73,83,79,78,32,32,32,32,70,82,65,77,69,32,84,73,77,69,32,71,82,65,80,72,32,32,32,32,70,80,83,32,67,79,85,78,84,69,82,32,32,32,32,32,32,32,32,32,83,84,65,82,84,32,65,84,32,76,79,71,73,78,32,32,32,32,32,32,70,82,65,77,69,32,71,69,78,69,82,65,84,73,79,78,32,32,32,32,76,79,87,32,76,65,84,69,78,67,89,32,32,32,32,32,32,32,32,32,77,79,84,73,79,78,32,81,85,65,76,73,84,89,32,32,32,32,32,32};
static const int UI_VALUES[180] = {50,88,32,32,32,32,32,32,32,32,32,32,51,88,32,32,32,32,32,32,32,32,32,32,65,55,50,32,32,32,32,32,32,32,32,32,65,57,48,32,32,32,32,32,32,32,32,32,65,49,50,48,32,32,32,32,32,32,32,32,52,88,32,32,32,32,32,32,32,32,32,32,65,54,48,32,32,32,32,32,32,32,32,32,79,70,70,32,32,32,32,32,32,32,32,32,79,78,32,32,32,32,32,32,32,32,32,32,80,82,69,68,73,67,84,32,32,32,32,32,66,65,76,65,78,67,69,68,32,32,32,32,70,65,83,84,32,32,32,32,32,32,32,32,82,69,70,73,78,69,32,32,32,32,32,32,65,68,65,80,84,73,86,69,32,32,32,32,85,78,65,86,65,73,76,65,66,76,69,32};
static const int UI_TEXTS[960] = {65,76,76,89,32,70,82,65,77,69,71,69,78,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,78,80,85,32,77,79,84,73,79,78,32,69,78,71,73,78,69,32,32,32,32,32,32,32,32,32,32,32,32,32,67,65,80,84,85,82,69,68,32,70,80,83,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,79,85,84,80,85,84,32,83,85,66,77,73,84,83,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,66,32,67,76,79,83,69,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,68,80,65,68,32,83,69,76,69,67,84,32,32,32,65,32,78,69,88,84,32,32,32,88,32,66,65,67,75,32,69,88,80,69,82,73,77,69,78,84,65,76,32,80,82,69,68,73,67,84,73,79,78,32,32,32,32,32,32,32,83,84,65,78,68,65,82,68,32,73,78,84,69,82,80,79,76,65,84,73,79,78,32,32,32,32,32,32,32,32,77,69,78,85,32,70,79,67,85,83,69,68,32,45,32,78,79,84,32,69,88,67,76,85,83,73,86,69,32,32,66,65,67,75,71,82,79,85,78,68,32,73,78,80,85,84,32,80,79,83,83,73,66,76,69,32,32,32,32,32,82,69,65,76,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,79,85,84,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,71,69,78,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,80,82,69,68,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,80,82,69,68,73,67,84,73,79,78,32,65,67,84,73,86,69,32,32,32,32,32,32,32,32,32,32,32,32,32,78,79,32,86,65,76,73,68,32,77,79,84,73,79,78,32,80,65,73,82,32,32,32,32,32,32,32,32,32,32,87,65,73,84,73,78,71,32,70,79,82,32,67,85,82,82,69,78,84,32,70,76,79,87,32,32,32,32,32,32,80,82,69,68,73,67,84,32,84,79,79,32,69,65,82,76,89,32,32,32,32,32,32,32,32,32,32,32,32,32,77,79,84,73,79,78,32,70,76,79,87,32,84,79,79,32,76,65,84,69,32,32,32,32,32,32,32,32,32,32,83,84,65,84,73,67,32,79,82,32,83,67,69,78,69,32,67,85,84,32,32,32,32,32,32,32,32,32,32,32,73,78,86,65,76,73,68,32,77,79,84,73,79,78,32,73,78,84,69,82,86,65,76,32,32,32,32,32,32,32,80,82,69,68,73,67,84,69,68,32,70,80,83,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,71,69,78,69,82,65,84,69,68,32,70,80,83,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,80,82,69,68,73,67,84,73,79,78,32,79,70,70,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,87,65,82,77,85,80,32,66,65,76,65,78,67,69,68,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,66,65,76,65,78,67,69,68,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,87,65,82,77,85,80,32,80,82,69,68,73,67,84,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,80,82,69,68,73,67,84,73,86,69,32,32,32,32,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,82,69,80,79,82,84,32,83,65,86,69,68,32,32,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,82,69,80,79,82,84,32,70,65,73,76,69,68,32,32,32,32,32,32,32,32,32,32,32,66,69,78,67,72,32,67,65,78,67,69,76,69,68,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32,69,78,65,66,76,69,32,70,71,32,70,73,82,83,84,32,32,32,32,32,32,32,32,32,32,32,32,32,32,32};

float glyph_alpha(int code, float2 p, float scale) {
    if (code < 32 || code > 127) return 0.0;
    float2 q=p/scale;
    if (any(q<0.0) || q.x>=24.0 || q.y>=32.0) return 0.0;
    int k=code-32;
    return tFont.SampleLevel(samp,(float2((k%16)*24,(k/16)*32)+q+0.5)/float2(384,192),0);
}
float text_alpha(float2 p, float scale, int group, int row) {
    float advance=15.0*scale;
    if (p.x<0 || p.y<0 || p.y>=32*scale) return 0;
    int col=(int)(p.x/advance);
    int code=32;
    if (group==0 && col<20) code=UI_LABELS[row*20+col];
    else if(group==1 && col<12) code=UI_VALUES[row*12+col];
    else if(group==2 && col<30) code=UI_TEXTS[row*30+col];
    return glyph_alpha(code,float2(p.x-col*advance+4.0*scale,p.y),scale);
}
float number_alpha(float2 p, int n, float scale) {
    float advance=17*scale;
    if(p.x<0||p.y<0||p.y>=32*scale) return 0;
    int c=(int)(p.x/advance);
    if(c>2) return 0;
    n=clamp(n,0,999);
    int code=c==0?(n>=100?48+n/100:32):c==1?(n>=10?48+(n/10)%10:32):48+n%10;
    return glyph_alpha(code,float2(p.x-c*advance+3*scale,p.y),scale);
}
float rr(float2 p,float2 origin,float2 size,float radius){
    float2 d=abs(p-origin-size*0.5)-(size*0.5-radius);
    return 1.0-smoothstep(-0.5,0.5,length(max(d,0.0))+min(max(d.x,d.y),0.0)-radius);
}
float3 ink(float3 base,float alpha,float3 color){return lerp(base,color,saturate(alpha));}
int row_value(int row){
    if(row==0)return clamp(uModeIdx,0,6);
    if(row==1)return uSplit!=0?8:7;
    if(row==2)return (uFlags&8)!=0?8:7;
    if(row==3)return uShowFps!=0?8:7;
    if(row==4)return (uFlags&16)!=0?8:7;
    if(row==5)return (uFlags&2)!=0?8:7;
    if(row==6)return (uFlags&32)!=0?9:10;
    if((uFlags&128)==0)return 14;
    if((uFlags&64)!=0)return 13;
    return (uFlags&1)!=0?12:11;
}
float3 draw_menu_hud(float3 base,float2 pos) {
    float scale=clamp(uRes.y/1080.0,0.6,1.15);
    float2 p=(pos-float2(16,67))/scale;
    if(any(p < -4.0)||p.x>650||p.y>624)return base;
    float3 dark=float3(0.026,0.036,0.052);
    float3 card=float3(0.058,0.079,0.105);
    float3 accent=float3(0.28,0.88,0.76);
    float3 textCol=float3(0.92,0.95,0.98);
    float3 muted=float3(0.57,0.66,0.73);
    float3 edge=float3(0.12,0.18,0.22);
    bool pred=(uFlags&32)!=0;
    float3 col=ink(base,rr(p,float2(0,0),float2(646,620),20)*0.99,dark);
    col=ink(col,rr(p,float2(19,19),float2(6,46),3),accent);
    col=ink(col,text_alpha(p-float2(34,12),1.28,2,0),textCol);
    col=ink(col,text_alpha(p-float2(35,43),0.83,2,1),muted);

    for(int metric=0;metric<3;metric++){
        float x=18+metric*207;
        col=ink(col,rr(p,float2(x,82),float2(196,79),13),edge);
        col=ink(col,rr(p,float2(x+1,83),float2(194,77),12),card);
        int label=metric==0?2:(metric==1?3:(pred?21:22));
        int value=metric==0?uRealFps:(metric==1?uOutFps:(pred?uPredFps:uGenFps));
        col=ink(col,text_alpha(p-float2(x+10,89),0.73,2,label),muted);
        col=ink(col,number_alpha(p-float2(x+10,109),value,1.40),accent);
    }

    int row=(int)((p.y-177)/91);
    int column=p.x>=322.0?1:0;
    int item=row*2+column;
    if(p.y>=177 && p.y<541 && item>=0 && item<8){
        float2 origin=float2(18+column*310,177+row*91);
        bool selected=item==uMenuSel;
        col=ink(col,rr(p,origin,float2(300,82),12),selected?accent:edge);
        col=ink(col,rr(p,origin+float2(2,2),float2(296,78),10),selected?float3(0.09,0.20,0.21):card);
        col=ink(col,text_alpha(p-origin-float2(12,9),0.82,0,item),muted);
        col=ink(col,text_alpha(p-origin-float2(12,36),1.18,1,row_value(item)),selected?accent:textCol);
        col=ink(col,rr(p,origin+float2(274,10),float2(13,13),4),selected?accent:edge);
    }
    int status=pred?((uPredPercent>0)?14:clamp(uPredReason+14,15,20)):23;
    col=ink(col,text_alpha(p-float2(18,544),0.77,2,status),pred&&uPredPercent==0?float3(1.0,0.72,0.38):accent);
    col=ink(col,text_alpha(p-float2(347,544),0.68,2,((uFlags&256)!=0)?8:9),muted);
    col=ink(col,text_alpha(p-float2(18,577),0.82,2,5),textCol);
    col=ink(col,text_alpha(p-float2(515,577),0.82,2,4),muted);
    return col;
}

// SteamOS Gamescope-style live frametime graph (64 samples, 0..33ms) next to FPS pill!
float3 draw_frametime_graph(float3 base, float2 pos) {
    int gx = int(pos.x) - 239;
    int gy = int(pos.y) - 14;
    if (gx < 0 || gy < 0 || gx >= 134 || gy >= 31) return base;

    bool border = (gx == 0 || gy == 0 || gx == 133 || gy == 30);
    float3 bg = border ? float3(0.20, 0.24, 0.30) : float3(0.03, 0.04, 0.06);
    float3 col = lerp(base, bg, border ? 0.85 : 0.72);

    int ix = gx - 3;
    int iy = 28 - gy; // 0 = bottom (0ms), 26 = top (33ms)
    if (ix < 0 || ix >= 128 || iy < 0 || iy > 26) return col;

    // Subtle horizontal guide lines at 8.3ms (120 FPS) and 16.7ms (60 FPS)
    if (iy == 7 || iy == 13) {
        col = lerp(col, float3(0.25, 0.30, 0.38), 0.55);
    }

    int idx = ix / 2; // 0..63
    float4 v = uGraph[idx >> 2];
    int lane = idx & 3;
    float ft = (lane == 0) ? v.x : ((lane == 1) ? v.y : ((lane == 2) ? v.z : v.w));
    int h = int(clamp(ft / 33.3, 0.0, 1.0) * 25.0);

    // Adaptive color relative to current output FPS (green = steady pacing, yellow = mild jitter, red = real spike!)
    float target_ft = 1000.0 / float(max(uOutFps, 24));
    float3 bar_col = (ft <= target_ft * 1.25) ? float3(0.22, 0.95, 0.45)
                   : ((ft <= target_ft * 1.55) ? float3(1.0, 0.85, 0.20) : float3(1.0, 0.30, 0.25));
    if (iy == h || iy == h - 1) {
        return bar_col;
    }
    if (iy < h) {
        return lerp(col, bar_col, 0.28);
    }
    return col;
}

float3 draw_fps_hud(float3 base, float2 pos) {
    float2 p=pos-float2(14,14);
    if(any(p<0)||p.x>=216||p.y>=46)return base;
    int tile=(int)(p.x/72.0);
    float2 q=p-float2(tile*72,0);
    bool pred=(uFlags&32)!=0;
    int label=tile==0?10:(tile==1?11:(pred?13:12));
    int value=tile==0?uRealFps:(tile==1?uOutFps:(pred?uPredFps:uGenFps));
    float3 accent=float3(0.28,0.88,0.76);
    float3 col=ink(base,rr(q,float2(0,0),float2(67,44),7)*0.96,float3(0.035,0.048,0.075));
    col=ink(col,text_alpha(q-float2(7,3),0.54,2,label),float3(0.65,0.73,0.79));
    col=ink(col,number_alpha(q-float2(5,18),value,0.78),tile==2&&value==0?float3(1.0,0.72,0.38):accent);
    return col;
}

float3 draw_benchmark_hud(float3 base,float2 pos) {
    if(uBenchPhase==0 || uMenuOpen!=0)return base;
    float2 p=pos-float2(14,66);
    if(any(p<0)||p.x>=330||p.y>=42)return base;
    float3 accent=float3(0.28,0.88,0.76);
    float3 col=ink(base,rr(p,float2(0,0),float2(326,40),8)*0.94,float3(0.035,0.048,0.075));
    col=ink(col,text_alpha(p-float2(10,8),0.79,2,23+clamp(uBenchPhase,1,8)),uBenchPhase>=6?float3(1.0,0.72,0.38):accent);
    if(uBenchPhase<=4) {
        col=ink(col,number_alpha(p-float2(270,8),uBenchSeconds,0.77),accent);
        col=ink(col,rr(p,float2(10,33),float2(max(2.0,306.0*(60-uBenchSeconds)/60.0),3),1),accent);
    }
    return col;
}
float color_err(float3 a, float3 b) {
    float3 d = abs(a - b);
    return dot(d, float3(0.30, 0.59, 0.11));
}

// Joint Bilateral Edge-Aware Flow Upsample (full 384x224 flow texels!)
float4 sample_flow_bilateral(float2 uv, float3 center_col) {
    float2 df = float2(1.0 / 384.0, 1.0 / 224.0);
    float4 fl_c = tFlow.Sample(samp, uv);
    float4 acc = fl_c;
    float wsum = 1.0;

    static const float2 N4[4] = {
        float2( 1.0,  0.0), float2(-1.0,  0.0),
        float2( 0.0,  1.0), float2( 0.0, -1.0)
    };
    [unroll]
    for (int k = 0; k < 4; k++) {
        float2 nuv = saturate(uv + N4[k] * df);
        float3 ncol = t1.Sample(samp, nuv).rgb;
        float w = exp(-color_err(center_col, ncol) * 28.0);
        acc += tFlow.Sample(samp, nuv) * w;
        wsum += w;
    }
    return acc / wsum;
}

// Ultra-lightweight 1-fetch pixel shader for Real Frame A (uMode==2) or B (uMode==1)
float4 ps_copy(VSOut i) : SV_TARGET {
    bool use_t0 = (uMode == 2);
    float3 out_col = use_t0 ? t0.Sample(samp, i.uv).rgb : t1.Sample(samp, i.uv).rgb;
    if (uSplit != 0 && abs(i.pos.x - uRes.x * 0.5) < 1.5) {
        out_col = float3(0.20, 0.90, 1.0);
    }
    if (i.pos.x < 380.0 && i.pos.y < 275.0) {
        if (uShowFps != 0) { out_col = draw_fps_hud(out_col, i.pos.xy); }
        if ((uFlags & 8) != 0) { out_col = draw_frametime_graph(out_col, i.pos.xy); }
    }
    if (uBenchPhase != 0) { out_col = draw_benchmark_hud(out_col, i.pos.xy); }
    if (uMenuOpen != 0) { out_col = draw_menu_hud(out_col, i.pos.xy); }
    return float4(out_col, 1.0);
}

struct RefineOut {
    float4 flow : SV_TARGET0;
    float  mask : SV_TARGET1;
};

// Runs ONCE per real game frame at 480x270 (~0.08ms GPU, ZERO branches, ZERO patchwork seams!):
// Native BF16 flow is already 12x cleaner than INT8, so we NEVER jump between neighbor vectors
// (eliminates torn patchwork on walls/pipes), and ONLY apply a smooth static-pixel blend for HUD/crosshair.
RefineOut ps_refine_flow(VSOut i) {
    float4 fl = tFlow.SampleLevel(samp, i.uv, 0);
    float  m  = tMask.SampleLevel(samp, i.uv, 0);

    float e_fl = color_err(
        t0.SampleLevel(samp, saturate(i.uv + fl.xy), 0).rgb,
        t1.SampleLevel(samp, saturate(i.uv + fl.zw), 0).rgb
    );
    float e_z = color_err(
        t0.SampleLevel(samp, i.uv, 0).rgb,
        t1.SampleLevel(samp, i.uv, 0).rgb
    );
    float static_w = saturate((e_fl - (e_z + 0.04)) / 0.06) * saturate((0.025 - e_z) / 0.02);

    RefineOut o;
    o.flow = fl * (1.0 - static_w);
    o.mask = lerp(m, 0.5, static_w);
    return o;
}

float4 ps_warp(VSOut i) : SV_TARGET {
    float3 out_col;
    bool fg_on = (uFlags & 2) != 0;
    bool raw_side = (!fg_on) || (uMode == 1) || (uSplit != 0 && i.uv.x > 0.5);

    if (raw_side) {
        out_col = t1.Sample(samp, i.uv).rgb;
    } else if (uMode == 3) {
        // Low-latency forward extrapolation from latest real frame t1 (zero 1-frame interpolation buffer!)
        min16float4 fl0 = (min16float4)tFlow.Sample(samp, i.uv);
        float2 uv_mid = saturate(i.uv + float2(fl0.xy) * uAlpha);
        float2 fl_b = tFlow.Sample(samp, uv_mid).xy;
        float2 uv_ext = i.uv + fl_b * (uAlpha * 2.0);
        float2 oob = max(max(-uv_ext, uv_ext - 1.0), 0.0) * uRes;
        float v_ext = 1.0 - smoothstep(0.0, 4.0, max(oob.x, oob.y));
        float3 c_ext = t1.Sample(samp, saturate(uv_ext)).rgb;
        float3 raw1_f = t1.Sample(samp, i.uv).rgb;
        float fb_err = length((float2(fl0.xy) + float2(fl0.zw)) * uRes);
        // Reduce rubber-sheet distortion in uncertain / discontinuous motion.
        // Preserve rapid coherent motion; attenuate large displacement only when
        // disagreement is also present. A rejected pixel keeps the real frame.
        float motion_px = length((uv_ext - i.uv) * uRes);
        float disagreement = smoothstep(5.0, 20.0, fb_err);
        float risky = max(disagreement, smoothstep(18.0, 60.0, motion_px) * smoothstep(2.0, 9.0, fb_err));
        out_col = lerp(raw1_f, c_ext, v_ext * (1.0 - risky));

        // 1:1 thin static HUD / crosshair lock (same universal high-freq check)
        min16float3 raw1 = (min16float3)raw1_f;
        min16float3 d1_c = (min16float3)td1.SampleLevel(samp, i.uv, 0).rgb;
        min16float3 rhf_v = abs(raw1 - d1_c);
        min16float raw_hf = (rhf_v.r + rhf_v.g + rhf_v.b) * min16float(0.3333333);
        if (raw_hf > min16float(0.06)) {
            min16float3 raw0 = (min16float3)t0.SampleLevel(samp, i.uv, 0).rgb;
            min16float3 re_v = abs(raw0 - raw1);
            min16float raw_err = (re_v.r + re_v.g + re_v.b) * min16float(0.3333333);
            min16float3 wd_v = abs((min16float3)out_col - raw1);
            min16float warp_diff = (wd_v.r + wd_v.g + wd_v.b) * min16float(0.3333333);
            min16float hud_w = saturate((min16float(0.05) - raw_err) * min16float(28.5))
                             * saturate((raw_hf - min16float(0.06)) * min16float(12.5))
                             * saturate((warp_diff - min16float(0.04)) * min16float(16.6));
            out_col = lerp(out_col, float3(raw1), float(hud_w));
        }
    } else {
        // Ultra-lean 4-fetch warp using pre-refined 384x224 flow & mask + native RDNA 3.5 FP16 (min16float)!
        min16float4 fl = (min16float4)tFlow.Sample(samp, i.uv);
        min16float  m  = (min16float)tMask.Sample(samp, i.uv);
        min16float  a  = (min16float)uAlpha;

        float2 uv0 = i.uv + float2(fl.xy) * (uAlpha * 2.0);
        float2 uv1 = i.uv + float2(fl.zw) * ((1.0 - uAlpha) * 2.0);

        // Soft screen-edge validity fade (eliminates border pixel smearing on fast 75px/frame pans, 0 extra fetches!)
        float2 oob0 = max(max(-uv0, uv0 - 1.0), 0.0) * uRes;
        float2 oob1 = max(max(-uv1, uv1 - 1.0), 0.0) * uRes;
        min16float v0 = min16float(1.0) - smoothstep(min16float(0.0), min16float(2.0), (min16float)max(oob0.x, oob0.y));
        min16float v1 = min16float(1.0) - smoothstep(min16float(0.0), min16float(2.0), (min16float)max(oob1.x, oob1.y));

        min16float3 best_c0 = (min16float3)t0.Sample(samp, saturate(uv0)).rgb;
        min16float3 best_c1 = (min16float3)t1.Sample(samp, saturate(uv1)).rgb;
        min16float3 d = abs(best_c0 - best_c1);
        min16float best_err = (d.r + d.g + d.b) * min16float(0.3333333);

        // Anti-Ghosting / Disocclusion Confidence (packed FP16 ALU, zero extra texture fetches!)
        min16float fb_err = (min16float)length((float2(fl.xy) + float2(fl.zw)) * uRes);
        min16float m_alpha = saturate(m + (min16float(0.5) - a));
        min16float ghost_w = max(smoothstep(min16float(0.08), min16float(0.22), best_err),
                                 smoothstep(min16float(6.0), min16float(18.0), fb_err) * min16float(0.75));
        min16float sharp_m = smoothstep(min16float(0.32), min16float(0.68), m_alpha);
        min16float final_m = lerp(m_alpha, sharp_m, ghost_w);

        // 1. Universal thin static HUD / crosshair ghost-copy killer (only runs on ~5% mismatched pixels!):
        // Static at source (|t0(uv)-t1(uv)| small) AND high-freq vs 384x224 L2-cached td -> unmistakable thin HUD/crosshair!
        if (best_err > min16float(0.06)) {
            float2 suv0 = saturate(uv0);
            float2 suv1 = saturate(uv1);
            min16float3 s0_t1 = (min16float3)t1.SampleLevel(samp, suv0, 0).rgb;
            min16float3 s1_t0 = (min16float3)t0.SampleLevel(samp, suv1, 0).rgb;
            min16float3 d0_0  = (min16float3)td0.SampleLevel(samp, suv0, 0).rgb;
            min16float3 d1_1  = (min16float3)td1.SampleLevel(samp, suv1, 0).rgb;
            min16float3 da0 = abs(best_c0 - s0_t1);
            min16float3 da1 = abs(best_c1 - s1_t0);
            min16float3 dh0 = abs(best_c0 - d0_0);
            min16float3 dh1 = abs(best_c1 - d1_1);
            min16float e_at_0 = (da0.r + da0.g + da0.b) * min16float(0.3333333);
            min16float e_at_1 = (da1.r + da1.g + da1.b) * min16float(0.3333333);
            min16float hf0 = (dh0.r + dh0.g + dh0.b) * min16float(0.3333333);
            min16float hf1 = (dh1.r + dh1.g + dh1.b) * min16float(0.3333333);
            min16float err_gate = saturate((best_err - min16float(0.06)) * min16float(20.0));
            min16float is_hud_0 = saturate((min16float(0.06) - e_at_0) * min16float(25.0)) * saturate((hf0 - min16float(0.06)) * min16float(12.5)) * err_gate;
            min16float is_hud_1 = saturate((min16float(0.06) - e_at_1) * min16float(25.0)) * saturate((hf1 - min16float(0.06)) * min16float(12.5)) * err_gate;
            v0 *= (min16float(1.0) - is_hud_0);
            v1 *= (min16float(1.0) - is_hud_1);
        }

        // Apply screen-edge & HUD-ghost validity weights (if one source is off-screen or hit a static HUD ghost, favor the clean source)
        min16float w0 = final_m * v0;
        min16float w1 = (min16float(1.0) - final_m) * v1;
        min16float wsum = w0 + w1;
        min16float vsum = v0 + v1;
        if (wsum > min16float(0.01)) {
            final_m = w0 / wsum;
        } else if (vsum > min16float(0.01)) {
            final_m = v0 / vsum;
        }
        out_col = float3(lerp(best_c1, best_c0, final_m));

        // 2. Universal 1:1 thin static HUD / 1-2px crosshair lock (zero hardcoded coordinates!)
        min16float3 raw1 = (min16float3)t1.SampleLevel(samp, i.uv, 0).rgb;
        // Conflicting warped colours AND inconsistent motion indicate unreliable
        // geometry. Prefer the nearest real endpoint over stretching those pixels.
        float uncertain = smoothstep(0.15, 0.34, float(best_err)) * smoothstep(8.0, 24.0, float(fb_err));
        if (uncertain > 0.01) {
            float3 real_near = uAlpha < 0.5 ? t0.SampleLevel(samp, i.uv, 0).rgb : float3(raw1);
            out_col = lerp(out_col, real_near, uncertain);
        }
        min16float3 d1_c = (min16float3)td1.SampleLevel(samp, i.uv, 0).rgb;
        min16float3 rhf_v = abs(raw1 - d1_c);
        min16float raw_hf = (rhf_v.r + rhf_v.g + rhf_v.b) * min16float(0.3333333);
        if (raw_hf > min16float(0.06)) {
            min16float3 raw0 = (min16float3)t0.SampleLevel(samp, i.uv, 0).rgb;
            min16float3 re_v = abs(raw0 - raw1);
            min16float raw_err = (re_v.r + re_v.g + re_v.b) * min16float(0.3333333);
            min16float3 wd_v = abs((min16float3)out_col - raw1);
            min16float warp_diff = (wd_v.r + wd_v.g + wd_v.b) * min16float(0.3333333);
            min16float hud_w = saturate((min16float(0.05) - raw_err) * min16float(28.5))
                             * saturate((raw_hf - min16float(0.06)) * min16float(12.5))
                             * saturate((warp_diff - min16float(0.04)) * min16float(16.6));
            out_col = lerp(out_col, float3(raw1), float(hud_w));
        }
    }

    // Crisp 2px vertical divider line in Split-Screen Comparison Mode (Left=Ally FrameGen, Right=RAW)
    if (uSplit != 0 && abs(i.pos.x - uRes.x * 0.5) < 1.5) {
        out_col = float3(0.20, 0.90, 1.0);
    }
    if (i.pos.x < 380.0 && i.pos.y < 275.0) {
        if (uShowFps != 0) { out_col = draw_fps_hud(out_col, i.pos.xy); }
        if ((uFlags & 8) != 0) { out_col = draw_frametime_graph(out_col, i.pos.xy); }
    }
    if (uBenchPhase != 0) { out_col = draw_benchmark_hud(out_col, i.pos.xy); }
    if (uMenuOpen != 0) { out_col = draw_menu_hud(out_col, i.pos.xy); }
    return float4(out_col, 1.0);
}
"#;

#[repr(C)]
struct ParamsCB {
    res: [f32; 2],
    mode: i32,
    show_fps: i32,
    real_fps: i32,
    out_fps: i32,
    alpha: f32,
    mode_idx: i32,
    split_mode: i32,
    menu_open: i32,
    menu_sel: i32,
    flags: i32,
    gen_fps: i32,
    pred_fps: i32,
    pred_reason: i32,
    pred_percent: i32,
    bench_phase: i32,
    bench_seconds: i32,
    bench_pad0: i32,
    bench_pad1: i32,
    graph: [f32; 64],
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize), // 100% touch-through & click-through!
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_SETCURSOR => {
            SetCursor(None);
            LRESULT(1)
        }
        WM_UPDATE_QUIT => { PENDING_ACTION.store(4, Ordering::Relaxed); LRESULT(0) }
        WM_TRAYICON => {
            let ev = (lparam.0 as u32) & 0xFFFF;
            if ev == WM_LBUTTONUP || ev == WM_LBUTTONDBLCLK {
                PENDING_ACTION.store(1, Ordering::Relaxed);
            } else if ev == WM_RBUTTONUP {
                if let Ok(hmenu) = CreatePopupMenu() {
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_TOGGLE, w!("Toggle FG (Alt+PgUp / View+R3)"));
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_MENU, w!("Open Menu (Alt+PgDn / View+Menu)"));
                    let boot_flags = MF_STRING | if AUTOSTART_STATE.load(Ordering::Relaxed) { MF_CHECKED } else { MF_UNCHECKED };
                    let _ = AppendMenuW(hmenu, boot_flags, IDM_TRAY_BOOT, w!("Start at Windows Boot"));
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_UPDATE, w!("Check for updates (Next channel)"));
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_BENCH, w!("Start/stop 60s benchmark (View+X)"));
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_REPORTS, w!("Open benchmark reports"));
                    let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, None);
                    let _ = AppendMenuW(hmenu, MF_STRING, IDM_TRAY_QUIT, w!("Quit Ally FrameGen"));
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = TrackPopupMenu(hmenu, TPM_BOTTOMALIGN | TPM_LEFTALIGN, pt.x, pt.y, 0, hwnd, None);
                    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
                    let _ = DestroyMenu(hmenu);
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            let id = wparam.0 as u32;
            let action = match id {
                1..=6 => id,
                11 => 1, // Alt+PageUp = Toggle FG
                16 => 6, // Alt+PageDown = In-game Menu
                _ => 0,
            };
            if action != 0 {
                PENDING_ACTION.store(action, Ordering::Relaxed);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match (wparam.0 & 0xFFFF) as usize {
                IDM_TRAY_TOGGLE => PENDING_ACTION.store(1, Ordering::Relaxed),
                IDM_TRAY_MENU => PENDING_ACTION.store(6, Ordering::Relaxed),
                IDM_TRAY_BOOT => PENDING_ACTION.store(7, Ordering::Relaxed),
                IDM_TRAY_QUIT => PENDING_ACTION.store(4, Ordering::Relaxed),
                IDM_TRAY_UPDATE => PENDING_ACTION.store(8, Ordering::Relaxed),
                IDM_TRAY_BENCH => PENDING_ACTION.store(9, Ordering::Relaxed),
                IDM_TRAY_REPORTS => PENDING_ACTION.store(10, Ordering::Relaxed),
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn load_app_icon() -> HICON {
    unsafe {
        if let Ok(hinst) = GetModuleHandleW(None) {
            if let Ok(ic) = LoadIconW(hinst, PCWSTR(1 as *const u16)) {
                return ic;
            }
        }
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    }
}

fn check_for_updates(hwnd: HWND, manual: bool) {
    use std::os::windows::process::CommandExt;
    let path = app_dir().join("update-next.ps1");
    if !path.is_file() {
        if manual { show_msg_box("Ally FrameGen Next", "The updater is not installed. Install the Next setup package first.", false); }
        return;
    }
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-ExecutionPolicy", "Bypass", "-File"])
        .arg(path).args(["-CurrentVersion", env!("CARGO_PKG_VERSION"), "-AppPid"])
        .arg(std::process::id().to_string()).arg("-WindowHandle").arg((hwnd.0 as isize).to_string())
        .creation_flags(CREATE_NO_WINDOW);
    if manual { cmd.arg("-Manual"); }
    if let Err(err) = cmd.spawn() {
        if manual { show_msg_box("Ally FrameGen Next", &format!("Unable to run updater: {err}"), true); }
    }
}

fn finish_comparison(b: benchmark::Benchmark, split_mode:&mut bool, completed:bool, reason:&str)->i32 {
    LATENCY_MODE.store(b.original.predictive, Ordering::Relaxed);
    ADAPT_QUALITY.store(b.original.adaptive, Ordering::Relaxed);
    USE_BLOCK1.store(b.original.block1, Ordering::Relaxed);
    *split_mode=b.original.split;
    match b.report(&app_dir().join("benchmarks"),completed,reason) {
        Ok(path)=>{eprintln!("[Ally FrameGen] Benchmark report: {}",path.display()); if completed {5}else{7}}
        Err(err)=>{eprintln!("[Ally FrameGen] Could not save benchmark: {err}");6}
    }
}

fn add_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.uCallbackMessage = WM_TRAYICON;
        nid.hIcon = load_app_icon();
        let tip: Vec<u16> = "Ally FrameGen (XDNA 2) - Alt+PgUp / Alt+PgDn".encode_utf16().collect();
        let n = tip.len().min(nid.szTip.len() - 1);
        nid.szTip[..n].copy_from_slice(&tip[..n]);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let mut nid = NOTIFYICONDATAW::default();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
}

fn find_ort_dll(base_dir: &Path) -> String {
    let candidates = [
        base_dir.join("onnxruntime.dll"),
        base_dir.join(r".venv\Lib\site-packages\onnxruntime\capi\onnxruntime.dll"),
    ];
    for c in &candidates {
        if c.exists() {
            return c.to_string_lossy().into_owned();
        }
    }
    "onnxruntime.dll".to_string()
}

fn is_vitis_ep_pkg_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("winml.amd.npu") || lower.contains("vitisai")
}

fn find_vitis_dll_in_dir(dir: &Path) -> Option<PathBuf> {
    let candidates = [
        dir.join(r"ExecutionProvider\onnxruntime_vitisai_ep.dll"),
        dir.join("onnxruntime_vitisai_ep.dll"),
    ];
    candidates.into_iter().find(|p| p.exists())
}

fn query_appx_vitis_ep(all_users: bool) -> Option<String> {
    use std::os::windows::process::CommandExt;
    let cmd = if all_users {
        "Get-AppxPackage -AllUsers | Where-Object { $_.Name -like '*WinML.AMD.NPU*' -or $_.Name -like '*VitisAI*' } | Sort-Object { [version]$_.Version } -Descending | ForEach-Object { $_.InstallLocation }"
    } else {
        "Get-AppxPackage | Where-Object { $_.Name -like '*WinML.AMD.NPU*' -or $_.Name -like '*VitisAI*' } | Sort-Object { [version]$_.Version } -Descending | ForEach-Object { $_.InstallLocation }"
    };
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", cmd])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let loc = line.trim();
        if loc.is_empty() {
            continue;
        }
        if let Some(dll) = find_vitis_dll_in_dir(Path::new(loc)) {
            return Some(dll.to_string_lossy().into_owned());
        }
    }
    None
}

fn find_vitis_ep_dll(base_dir: &Path) -> String {
    // 1. Optional explicit override via environment variable
    if let Ok(env_path) = std::env::var("ALLY_FG_VITIS_EP") {
        let p = PathBuf::from(env_path.trim());
        if p.exists() {
            return p.to_string_lossy().into_owned();
        }
    }
    // 2. Local DLL placed next to ally_fg.exe
    if let Some(local) = find_vitis_dll_in_dir(base_dir) {
        return local.to_string_lossy().into_owned();
    }
    // 3. Current-user AppxPackage query (works WITHOUT admin rights on Windows 11,
    //    discovers both Microsoft.WinML.AMD.NPU.* and WindowsWorkload.EP.AMD.VitisAI.*)
    if let Some(dll) = query_appx_vitis_ep(false) {
        return dll;
    }
    // 4. Direct WindowsApps directory scan (when readable)
    if let Ok(entries) = std::fs::read_dir(r"C:\Program Files\WindowsApps") {
        let mut matches: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(is_vitis_ep_pkg_name)
                    .unwrap_or(false)
            })
            .collect();
        // Prefer WinML.AMD.NPU (2.x) over WindowsWorkload.EP.AMD.VitisAI (1.8.x), newest first
        matches.sort_by(|a, b| {
            let sa = a.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let sb = b.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let pa = sa.to_ascii_lowercase().contains("winml.amd.npu");
            let pb = sb.to_ascii_lowercase().contains("winml.amd.npu");
            pa.cmp(&pb).then_with(|| sa.cmp(sb))
        });
        for dir in matches.into_iter().rev() {
            if let Some(dll) = find_vitis_dll_in_dir(&dir) {
                return dll.to_string_lossy().into_owned();
            }
        }
    }
    // 5. AllUsers AppxPackage fallback (when running elevated)
    if let Some(dll) = query_appx_vitis_ep(true) {
        return dll;
    }
    r"C:\Program Files\WindowsApps\Microsoft.WinML.AMD.NPU.EP.Framework.2_2.1000.81.0_x64__8wekyb3d8bbwe\ExecutionProvider\onnxruntime_vitisai_ep.dll".to_string()
}

fn compile_shader(entry: PCSTR, target: PCSTR) -> Vec<u8> {
    unsafe {
        let mut blob = None;
        let mut err = None;
        let hr = D3DCompile(
            HLSL_SRC.as_ptr() as *const c_void,
            HLSL_SRC.len(),
            None, None, None,
            entry, target, 1u32 << 15, 0, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            &mut blob, Some(&mut err),
        );
        if hr.is_err() {
            if let Some(e) = err {
                let s = std::slice::from_raw_parts(e.GetBufferPointer() as *const u8, e.GetBufferSize());
                panic!("HLSL compile error: {}", String::from_utf8_lossy(s));
            }
            panic!("HLSL compile failed: {:?}", hr);
        }
        let b = blob.unwrap();
        std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec()
    }
}

fn create_overlay_hwnd(w: i32, h: i32) -> HWND {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap();
        let cls = w!("Ally_FG_DX11_CLS");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            hIcon: load_app_icon(),
            lpszClassName: cls,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
            cls,
            w!("Ally FrameGen (XDNA 2)"),
            WS_POPUP | WS_VISIBLE,
            0, 0, w, h,
            None, None, hinst, None,
        ).expect("CreateWindowExW failed");
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        hwnd
    }
}

// Foreground focus is a best-effort Windows input routing hint, not an XInput block.
// Keep the existing click-through window and restore its style on every exit.
struct MenuFocus {
    previous: HWND,
    original_style: isize,
    requested: bool,
    attempted: bool,
    acquired: bool,
}
impl MenuFocus {
    fn new() -> Self {
        Self { previous: HWND::default(), original_style: 0, requested: false, attempted: false, acquired: false }
    }
    fn begin(&mut self, hwnd: HWND, enabled: bool) {
        if !enabled { return; }
        unsafe {
            let fg = GetForegroundWindow();
            self.previous = if fg == hwnd { HWND::default() } else { fg };
            self.original_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            self.requested = true;
            self.attempted = false;
            self.acquired = false;
            // The overlay is still click-through; activation is allowed only during the menu.
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, self.original_style & !(WS_EX_NOACTIVATE.0 as isize));
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
    }
    fn activate_if_visible(&mut self, hwnd: HWND, visible: bool) {
        if !self.requested || self.attempted || !visible { return; }
        self.attempted = true;
        unsafe {
            // Windows may deny foreground activation: do not bypass that policy.
            let _ = SetForegroundWindow(hwnd);
            self.acquired = GetForegroundWindow() == hwnd;
        }
        eprintln!("[Ally FrameGen] Menu foreground acquired: {}", self.acquired);
    }
    fn focused(&self, hwnd: HWND) -> bool {
        self.requested && unsafe { GetForegroundWindow() == hwnd }
    }
    fn lost(&self, hwnd: HWND) -> bool {
        self.acquired && !self.focused(hwnd)
    }
    fn end(&mut self, hwnd: HWND) {
        if !self.requested { return; }
        unsafe {
            // Never steal focus if the user switched to another window.
            if GetForegroundWindow() == hwnd && !self.previous.0.is_null() && IsWindow(self.previous).as_bool() {
                let _ = SetForegroundWindow(self.previous);
            }
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, self.original_style);
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
        }
        *self = Self::new();
    }
}

struct NpuResult {
    gen: u64,
    pair_a: u64,
    pair_b: u64,
    ready: bool,
    scene_cut: bool,
    is_static: bool,
    bgra_recycled: Vec<u8>,
    flow_i16: Vec<i16>,
    mask_u8: Vec<u8>,
    npu_ms: f64,
    done_at: Instant,
    error: Option<String>,
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const NEXT_RUN_VALUE: &str = "Ally_FG_Next";
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn cfg_path() -> PathBuf {
    app_dir().join("ally_fg.cfg")
}

fn is_autostart_enabled() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg.exe")
        .args(["query", RUN_KEY, "/v", NEXT_RUN_VALUE])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn set_autostart(enable: bool) -> bool {
    use std::os::windows::process::CommandExt;
    if enable {
        let exe = std::env::current_exe().unwrap_or_else(|_| app_dir().join("ally_fg.exe"));
        // GUI subsystem binary runs without a console window, so launch directly (no VBS needed!)
        let val = format!("\"{}\" --start-hidden", exe.to_string_lossy());
        let _ = std::process::Command::new("reg.exe")
            .args(["add", RUN_KEY, "/v", NEXT_RUN_VALUE, "/t", "REG_SZ", "/d", &val, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    } else {
        let _ = std::process::Command::new("reg.exe")
            .args(["delete", RUN_KEY, "/v", NEXT_RUN_VALUE, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(app_dir().join("run_autostart.vbs"));
    }
    is_autostart_enabled()
}

#[derive(Clone, Copy, Debug)]
struct ProfileCfg {
    mode_idx: i32,
    show_graph: bool,
    show_fps: i32,
    use_b1: bool,
}

fn profiles_path() -> PathBuf {
    app_dir().join("ally_fg_profiles.ini")
}

fn parse_profiles_str(txt: &str) -> BTreeMap<String, ProfileCfg> {
    let mut map = BTreeMap::new();
    let mut cur_key: Option<String> = None;
    let mut cur_cfg = ProfileCfg {
        mode_idx: 0,
        show_graph: true,
        show_fps: 1,
        use_b1: false,
    };
    for raw in txt.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() > 2 {
            if let Some(k) = cur_key.take() {
                map.insert(k, cur_cfg);
            }
            cur_key = Some(line[1..line.len() - 1].trim().to_ascii_lowercase());
            cur_cfg = ProfileCfg {
                mode_idx: 0,
                show_graph: true,
                show_fps: 1,
                use_b1: false,
            };
        } else if let Some((k, v)) = line.split_once('=') {
            let n = v.trim().parse::<i32>().unwrap_or(0);
            match k.trim() {
                "mode_idx" => cur_cfg.mode_idx = n.clamp(0, 6),
                "show_graph" => cur_cfg.show_graph = n != 0,
                "show_fps" => cur_cfg.show_fps = if n != 0 { 1 } else { 0 },
                "use_b1" => cur_cfg.use_b1 = n != 0,
                _ => {}
            }
        }
    }
    if let Some(k) = cur_key {
        map.insert(k, cur_cfg);
    }
    map
}

fn load_profiles() -> BTreeMap<String, ProfileCfg> {
    let Ok(txt) = std::fs::read_to_string(profiles_path()) else {
        return BTreeMap::new();
    };
    parse_profiles_str(&txt)
}

fn save_profiles(profiles: &BTreeMap<String, ProfileCfg>) {
    let mut out = String::from("# Ally FrameGen Per-Game Auto-Profiles (managed automatically)\n");
    for (exe, cfg) in profiles {
        out.push_str(&format!(
            "\n[{exe}]\nmode_idx={}\nshow_graph={}\nshow_fps={}\nuse_b1={}\n",
            cfg.mode_idx,
            if cfg.show_graph { 1 } else { 0 },
            cfg.show_fps,
            if cfg.use_b1 { 1 } else { 0 },
        ));
    }
    let _ = std::fs::write(profiles_path(), out);
}

fn get_foreground_game_exe() -> Option<String> {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return None;
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        let exe = Path::new(&full).file_name()?.to_string_lossy().to_ascii_lowercase();
        const IGNORED: &[&str] = &[
            "ally_fg.exe",
            "npu_fg.exe",
            "explorer.exe",
            "searchhost.exe",
            "shellexperiencehost.exe",
            "startmenuexperiencehost.exe",
            "applicationframehost.exe",
            "textinputhost.exe",
            "taskmgr.exe",
            "lockapp.exe",
            "dwm.exe",
            "armourycrate.exe",
            "armourycrate.usersessionhelper.exe",
            "armourycratese.usersessionhelper.exe",
            "gamingservicesui.exe",
            "pickerhost.exe",
            "acse.exe",
        ];
        if IGNORED.contains(&exe.as_str()) {
            return None;
        }
        Some(exe)
    }
}

fn save_cfg(mode_idx: i32, show_graph: bool, show_fps: i32, use_b1: bool) {
    let txt = format!(
        "mode_idx={mode_idx}\nshow_graph={}\nshow_fps={show_fps}\nuse_b1={}\n",
        if show_graph { 1 } else { 0 },
        if use_b1 { 1 } else { 0 },
    );
    let _ = std::fs::write(cfg_path(), txt);
}

fn load_cfg(mode_idx: &mut i32, show_graph: &mut bool, show_fps: &mut i32, use_b1: &mut bool) {
    if let Ok(txt) = std::fs::read_to_string(cfg_path()) {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let n = v.trim().parse::<i32>().unwrap_or(0);
                match k.trim() {
                    "mode_idx" => *mode_idx = n.clamp(0, 6),
                    "show_graph" => *show_graph = n != 0,
                    "show_fps" => *show_fps = if n != 0 { 1 } else { 0 },
                    "use_b1" => *use_b1 = n != 0,
                    _ => {}
                }
            }
        }
    }
}

fn show_msg_box(title: &str, msg: &str, is_error: bool) {
    let mut t: Vec<u16> = title.encode_utf16().collect();
    t.push(0);
    let mut m: Vec<u16> = msg.encode_utf16().collect();
    m.push(0);
    let flags = MB_OK | if is_error { MB_ICONERROR } else { MB_ICONINFORMATION };
    unsafe {
        let _ = MessageBoxW(HWND(std::ptr::null_mut()), PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), flags);
    }
}

fn main() {
    // Prevent accidental double-launch when double-clicking ally_fg.exe
    let _single_instance_mutex = unsafe {
        let h = CreateMutexW(None, false, w!("Local\\AllyFG_SingleInstance_v1")).ok();
        if GetLastError() == ERROR_ALREADY_EXISTS {
            show_msg_box(
                "Ally FrameGen",
                "Ally FrameGen is already running in the system tray.\n\nPress Alt+PageUp (or View+R3) to toggle FrameGen, or Alt+PageDown (View+Menu) to open the menu.",
                false,
            );
            if let Some(mh) = h { let _ = CloseHandle(mh); }
            return;
        }
        h
    };

    let args: Vec<String> = std::env::args().collect();
    let mut duration_s: f64 = 0.0;
    let mut show_fps: i32 = 1;
    let mut mode_idx: i32 = 0; // 0=2X, 1=3X, 2=A72, 3=A90, 4=A120, 5=4X, 6=A60
    let mut show_graph: bool = true;
    let mut autostart_on: bool = is_autostart_enabled();
    AUTOSTART_STATE.store(autostart_on, Ordering::Relaxed);
    let mut start_hidden: bool = false;
    let mut focus_menu_enabled = true;
    let mut auto_update_check = true;
    let mut stats_out = String::new();
    let mut ready_file = String::new();
    let mut pipeline_mode: u8 = 2; // 0=baseline, 1=exp_a (async NPU recv), 2=exp_ab (early staging + async NPU recv)
    let mut use_two_slots: bool = true;
    let mut mode_override: Option<i32> = None;

    let mut use_b1_init: bool = false;
    if let Ok(cfg) = std::fs::read_to_string(app_dir().join("next.cfg")) {
        LATENCY_MODE.store(cfg.lines().any(|l| l == "prediction=1"), Ordering::Relaxed);
        ADAPT_QUALITY.store(cfg.lines().any(|l| l == "adaptive_quality=1"), Ordering::Relaxed);
    }
    load_cfg(&mut mode_idx, &mut show_graph, &mut show_fps, &mut use_b1_init);
    USE_BLOCK1.store(use_b1_init, Ordering::Relaxed);

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--duration" if i + 1 < args.len() => { duration_s = args[i + 1].parse().unwrap_or(0.0); i += 1; }
            "--mult" if i + 1 < args.len() => {
                let m = args[i + 1].parse::<i32>().unwrap_or(2);
                if let Some(idx) = policy::mode_from_multiplier(m) { mode_idx = idx; mode_override = Some(idx); }
                i += 1;
            }
            "--pipeline" if i + 1 < args.len() => {
                pipeline_mode = match args[i + 1].as_str() {
                    "baseline" | "0" => 0,
                    "a" | "1" => 1,
                    _ => 2,
                };
                i += 1;
            }
            "--slots" if i + 1 < args.len() => {
                use_two_slots = args[i + 1].as_str() != "1";
                i += 1;
            }
            "--mode" if i + 1 < args.len() => {
                let m = args[i + 1].parse::<i32>().unwrap_or(mode_idx).clamp(0, 6);
                mode_idx = m;
                mode_override = Some(m);
                i += 1;
            }
            "--low-latency" => { LATENCY_MODE.store(true, Ordering::Relaxed); }
            "--adaptive-quality" => { ADAPT_QUALITY.store(true, Ordering::Relaxed); }
            "--start-hidden" => { start_hidden = true; }
            "--no-menu-focus" => { focus_menu_enabled = false; }
            "--no-update-check" => { auto_update_check = false; }
            "--no-badge" | "--no-fps" => { show_fps = 0; }
            "--stats" if i + 1 < args.len() => { stats_out = args[i + 1].clone(); i += 1; }
            "--ready" if i + 1 < args.len() => { ready_file = args[i + 1].clone(); i += 1; }
            _ => {}
        }
        i += 1;
    }

    unsafe {
        let _ = SetProcessDpiAwareness(PROCESS_PER_MONITOR_DPI_AWARE);
        let _ = SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        timeBeginPeriod(1);
    }

    // 1. Spawn dedicated XDNA 2 NPU Worker Thread with (gen, frame_id) pair tagging & zero-latency Event wakeup!
    let (tx_in, rx_in) = mpsc::sync_channel::<(u64, u64, Vec<u8>, Vec<i16>, Vec<u8>)>(1);
    let (tx_out, rx_out) = mpsc::sync_channel::<NpuResult>(1);
    let (tx_init, rx_init) = mpsc::sync_channel::<Result<bool, String>>(1);
    let npu_event = unsafe { CreateEventW(None, false, false, None).ok() };
    let npu_event_raw: isize = npu_event.map(|h| h.0 as isize).unwrap_or(0);

    let base_dir = app_dir();
    let ort_dll = find_ort_dll(&base_dir);
    let vitis_dll = find_vitis_ep_dll(&base_dir);
    let enc_model = base_dir.join("rife_encode_384x224_ctx.onnx").to_string_lossy().into_owned();
    let b0_model = base_dir.join("rife_block0_384x224_ctx.onnx").to_string_lossy().into_owned();
    let b1_model = base_dir.join("rife_block1_384x224_ctx.onnx").to_string_lossy().into_owned();
    let cache_dir = base_dir.to_string_lossy().into_owned();

    // Friendly pre-flight checks before spawning NPU thread (no cryptic WindowsApps Error 126!)
    let mut missing_files = Vec::new();
    if !Path::new(&ort_dll).exists() { missing_files.push("onnxruntime.dll"); }
    if !Path::new(&enc_model).exists() { missing_files.push("rife_encode_384x224_ctx.onnx"); }
    if !Path::new(&b0_model).exists() { missing_files.push("rife_block0_384x224_ctx.onnx"); }
    if !missing_files.is_empty() {
        let list = missing_files.join("\n  • ");
        show_msg_box(
            "Ally FrameGen — Missing Files",
            &format!(
                "Some required runtime files were not found next to ally_fg.exe:\n\n  • {list}\n\nPlease extract the full Ally FrameGen release ZIP into one folder and keep all files together."
            ),
            true,
        );
        return;
    }
    if !Path::new(&vitis_dll).exists() {
        show_msg_box(
            "Ally FrameGen — AMD XDNA 2 NPU Not Found",
            "A compatible AMD XDNA 2 NPU runtime was not found on this PC.\n\nAlly FrameGen is built for Windows 11 handhelds and PCs with an AMD XDNA 2 NPU — such as the ROG Xbox Ally X (Ryzen AI Z2 Extreme) or Ryzen AI 300 series.\n\nIf you are on a supported device, please install the latest AMD NPU driver and Windows 11 updates (Windows ML AMD NPU Execution Provider).",
            true,
        );
        return;
    }
    eprintln!("[NPU] Auto-discovered VitisAI EP: {vitis_dll}");

    let npu_thread = std::thread::spawn(move || {
        unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); }
        let t_init = Instant::now();
        let res = NpuFlowEngine::new(
            &ort_dll,
            &vitis_dll,
            &enc_model,
            &b0_model,
            Some(&b1_model),
            &cache_dir,
        );
        let mut npu = match res {
            Ok(e) => {
                eprintln!("[NPU] Pre-compiled XDNA 2 EP Context (enc+b0+b1 native 192x112) ready in {:.2}s!", t_init.elapsed().as_secs_f64());
                let _ = tx_init.send(Ok(e.has_b1));
                e
            }
            Err(err) => {
                let _ = tx_init.send(Err(err));
                return;
            }
        };
        while let Ok((gen, frame_id, bgra, mut flow_buf, mut mask_buf)) = rx_in.recv() {
            let t0 = Instant::now();
            let (ready, err_opt) = match npu.process_frame(gen, frame_id, &bgra, ENC_W * 4, USE_BLOCK1.load(Ordering::Relaxed)) {
                Ok(r) => (r, None),
                Err(e) => (false, Some(e)),
            };
            let done_at = Instant::now();
            let npu_ms = done_at.duration_since(t0).as_secs_f64() * 1000.0;
            if ready && !npu.last_is_static {
                for (dst, &src) in flow_buf.iter_mut().zip(npu.flow_uv.iter()) {
                    *dst = (src.clamp(-1.0, 1.0) * 32767.0) as i16;
                }
                for (dst, &src) in mask_buf.iter_mut().zip(npu.mask.iter()) {
                    *dst = (src.clamp(0.0, 1.0) * 255.0) as u8;
                }
            }
            let msg = NpuResult {
                gen,
                pair_a: npu.last_pair_a,
                pair_b: npu.last_pair_b,
                ready,
                scene_cut: npu.last_scene_cut,
                is_static: npu.last_is_static,
                bgra_recycled: bgra,
                flow_i16: flow_buf,
                mask_u8: mask_buf,
                npu_ms,
                done_at,
                error: err_opt,
            };
            if tx_out.send(msg).is_err() {
                break;
            }
            if npu_event_raw != 0 {
                unsafe { let _ = SetEvent(HANDLE(npu_event_raw as *mut c_void)); }
            }
        }
    });
    let has_b1_model = match rx_init.recv() {
        Ok(Ok(has_b1)) => has_b1,
        Ok(Err(err)) => {
            eprintln!("[Ally FrameGen] Startup error: {err}");
            show_msg_box(
                "Ally FrameGen — Startup Error",
                &format!(
                    "Failed to initialize AMD XDNA 2 NPU engine:\n\n{err}\n\nPlease make sure:\n1. onnxruntime.dll and rife_*_ctx.onnx are in the same folder as ally_fg.exe\n2. You are on Windows 11 with an AMD XDNA 2 NPU and Windows ML AMD NPU EP installed."
                ),
                true,
            );
            return;
        }
        Err(err) => {
            eprintln!("[Ally FrameGen] NPU worker channel closed: {err}");
            show_msg_box("Ally FrameGen — Startup Error", &format!("NPU worker thread exited unexpectedly: {err}"), true);
            return;
        }
    };
    if !has_b1_model {
        USE_BLOCK1.store(false, Ordering::Relaxed);
    }

    // 2. Create D3D11 Device + DXGI Desktop Duplication (keep adapter for clean re-enum on mode switch!)
    let (device, ctx, adapter, mut dup, mut width, mut height) = unsafe {
        let mut dev = None;
        let mut ctx = None;
        let fl = [D3D_FEATURE_LEVEL_11_0];
        D3D11CreateDevice(
            None, D3D_DRIVER_TYPE_HARDWARE, None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED,
            Some(&fl), D3D11_SDK_VERSION,
            Some(&mut dev), None, Some(&mut ctx),
        ).expect("D3D11CreateDevice failed");
        let dev = dev.unwrap();
        let ctx = ctx.unwrap();

        let dxgi_dev: IDXGIDevice = dev.cast().unwrap();
        let _ = dxgi_dev.SetGPUThreadPriority(0); // Normal GPU priority: zero preemption of game DX12 queues!
        if let Ok(dxgi_dev1) = dev.cast::<IDXGIDevice1>() {
            let _ = dxgi_dev1.SetMaximumFrameLatency(1);
        }
        let adapter: IDXGIAdapter = dxgi_dev.GetAdapter().unwrap();
        let output: IDXGIOutput = adapter.EnumOutputs(0).unwrap();
        let output1: IDXGIOutput1 = output.cast().unwrap();
        let desc = output.GetDesc().unwrap();
        let w = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left) as u32;
        let h = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top) as u32;
        let dup = output1.DuplicateOutput(&dev).expect("DuplicateOutput failed");
        (dev, ctx, adapter, Some(dup), w, h)
    };
    eprintln!("[DX11] Desktop Duplication ready: {width}x{height}");

    // 3. Create Borderless Topmost Flip-Model DX11 SwapChain with VRR/FreeSync (ALLOW_TEARING on 3 buffers)
    let hwnd = create_overlay_hwnd(width as i32, height as i32);
    add_tray_icon(hwnd);
    let (swap_chain, mut rtv_back, sc_flags, present_flags) = unsafe {
        let dxgi_dev: IDXGIDevice = device.cast().unwrap();
        let adapter: IDXGIAdapter = dxgi_dev.GetAdapter().unwrap();
        let factory: IDXGIFactory2 = adapter.GetParent().unwrap();

        let allow_tearing = factory.cast::<IDXGIFactory5>().ok().map(|f5| {
            let mut supported: u32 = 0;
            let hr = f5.CheckFeatureSupport(
                DXGI_FEATURE_PRESENT_ALLOW_TEARING,
                &mut supported as *mut u32 as *mut c_void,
                std::mem::size_of::<u32>() as u32,
            );
            hr.is_ok() && supported != 0
        }).unwrap_or(false);

        let sc_flags = if allow_tearing { DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32 } else { 0 };
        let p_flags = if allow_tearing { DXGI_PRESENT_ALLOW_TEARING } else { DXGI_PRESENT(0) };

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 3,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            Flags: sc_flags,
            ..Default::default()
        };
        let sc = factory.CreateSwapChainForHwnd(&device, hwnd, &sc_desc, None, None).expect("CreateSwapChainForHwnd failed");
        let bb: ID3D11Texture2D = sc.GetBuffer(0).unwrap();
        let mut rtv = None;
        device.CreateRenderTargetView(&bb, None, Some(&mut rtv)).unwrap();
        eprintln!("[DX11] SwapChain ready (BufferCount=3, VRR/ALLOW_TEARING={allow_tearing})");
        (sc, rtv.unwrap(), sc_flags, p_flags)
    };

    // 4. Shaders, Sampler, Constant Buffer, Textures
    let (vs, ps_down, ps_copy, ps_refine, ps_warp, sampler, cb) = unsafe {
        let vs_b = compile_shader(s!("vs_main"), s!("vs_5_0"));
        let pd_b = compile_shader(s!("ps_downscale"), s!("ps_5_0"));
        let pc_b = compile_shader(s!("ps_copy"), s!("ps_5_0"));
        let pr_b = compile_shader(s!("ps_refine_flow"), s!("ps_5_0"));
        let pw_b = compile_shader(s!("ps_warp"), s!("ps_5_0"));
        let mut vs = None; let mut pd = None; let mut pc = None; let mut pr = None; let mut pw = None;
        device.CreateVertexShader(&vs_b, None, Some(&mut vs)).unwrap();
        device.CreatePixelShader(&pd_b, None, Some(&mut pd)).unwrap();
        device.CreatePixelShader(&pc_b, None, Some(&mut pc)).unwrap();
        device.CreatePixelShader(&pr_b, None, Some(&mut pr)).unwrap();
        device.CreatePixelShader(&pw_b, None, Some(&mut pw)).unwrap();

        let s_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ..Default::default()
        };
        let mut samp = None;
        device.CreateSamplerState(&s_desc, Some(&mut samp)).unwrap();

        let cb_desc = D3D11_BUFFER_DESC {
            ByteWidth: std::mem::size_of::<ParamsCB>() as u32,
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            ..Default::default()
        };
        let mut cb = None;
        device.CreateBuffer(&cb_desc, None, Some(&mut cb)).unwrap();
        (vs.unwrap(), pd.unwrap(), pc.unwrap(), pr.unwrap(), pw.unwrap(), samp.unwrap(), cb.unwrap())
    };

    let make_tex = |w: u32, h: u32, fmt: DXGI_FORMAT, bind: u32, usage: D3D11_USAGE, cpu: u32| -> ID3D11Texture2D {
        unsafe {
            let td = D3D11_TEXTURE2D_DESC {
                Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: fmt,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: 0,
            };
            let mut t = None;
            device.CreateTexture2D(&td, None, Some(&mut t)).unwrap();
            t.unwrap()
        }
    };

    let srv_font = unsafe {
        let bytes = include_bytes!("../assets/ui-font.r8");
        assert_eq!(bytes.len(), 384 * 192);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 384, Height: 192, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0, MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA { pSysMem: bytes.as_ptr() as *const c_void, SysMemPitch: 384, SysMemSlicePitch: 384*192 };
        let mut tex = None;
        device.CreateTexture2D(&desc, Some(&init), Some(&mut tex)).expect("UI font texture");
        let mut srv = None;
        device.CreateShaderResourceView(&tex.unwrap(), None, Some(&mut srv)).expect("UI font SRV");
        srv.unwrap()
    };

    // 4-slot indexed GPU ring + 2-slot staging ring with exact (gen, frame_id, timestamp) contract!
    let mut t_ring: [ID3D11Texture2D; 4] = std::array::from_fn(|_| {
        make_tex(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_USAGE_DEFAULT, 0)
    });
    let mut srv_ring: [ID3D11ShaderResourceView; 4] = std::array::from_fn(|idx| unsafe {
        let mut s = None;
        device.CreateShaderResourceView(&t_ring[idx], None, Some(&mut s)).unwrap();
        s.unwrap()
    });
    let down_bind = (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32;
    let d_ring: [ID3D11Texture2D; 4] = std::array::from_fn(|_| {
        make_tex(ENC_W as u32, ENC_H as u32, DXGI_FORMAT_B8G8R8A8_UNORM, down_bind, D3D11_USAGE_DEFAULT, 0)
    });
    let rtv_d_ring: [ID3D11RenderTargetView; 4] = std::array::from_fn(|idx| unsafe {
        let mut r = None;
        device.CreateRenderTargetView(&d_ring[idx], None, Some(&mut r)).unwrap();
        r.unwrap()
    });
    let srv_d_ring: [ID3D11ShaderResourceView; 4] = std::array::from_fn(|idx| unsafe {
        let mut s = None;
        device.CreateShaderResourceView(&d_ring[idx], None, Some(&mut s)).unwrap();
        s.unwrap()
    });
    let mut qpc_freq_i: i64 = 1;
    let mut qpc_origin_i: i64 = 0;
    unsafe {
        let _ = QueryPerformanceFrequency(&mut qpc_freq_i);
        let _ = QueryPerformanceCounter(&mut qpc_origin_i);
    }
    let qpc_freq = (qpc_freq_i.max(1)) as f64;
    let qpc_now_s = || -> f64 {
        let mut c: i64 = 0;
        unsafe { let _ = QueryPerformanceCounter(&mut c); }
        (c - qpc_origin_i) as f64 / qpc_freq
    };
    let qpc_raw_to_s = |raw: i64| -> f64 {
        (raw - qpc_origin_i) as f64 / qpc_freq
    };

    let t_init_ring = Instant::now();
    let mut ring_id: [u64; 4] = [0; 4];
    let mut ring_gen: [u64; 4] = [0; 4];
    let mut ring_t: [Instant; 4] = [t_init_ring; 4];
    let mut ring_qpc_s: [f64; 4] = [0.0; 4];
    let mut ring_wr: usize = 0;

    let stage_tex: [ID3D11Texture2D; 2] = std::array::from_fn(|_| {
        make_tex(ENC_W as u32, ENC_H as u32, DXGI_FORMAT_B8G8R8A8_UNORM, 0, D3D11_USAGE_STAGING, D3D11_CPU_ACCESS_READ.0 as u32)
    });
    let mut stage_id: [u64; 2] = [0; 2];
    let mut stage_gen: [u64; 2] = [0; 2];
    let mut stage_t: [Instant; 2] = [t_init_ring; 2];
    let mut stage_pending: [bool; 2] = [false; 2];
    let mut stage_wr: usize = 0;

    #[derive(Clone, Copy, Default)]
    struct FlowSlot {
        valid: bool,
        gen: u64,
        id_a: u64,
        id_b: u64,
        slot_a: usize,
        slot_b: usize,
        qpc_a: f64,
        qpc_b: f64,
        scene_cut: bool,
    }

    let mut capture_gen: u64 = 1;
    let mut flow_slots: [FlowSlot; 2] = [FlowSlot::default(); 2];
    let mut last_disp_flow_slot: usize = 0;
    let mut fallback_slot: usize = 0;
    let mut fallback_qpc: f64 = 0.0;
    let mut active_id_b: u64 = 0;
    let mut ema_pipe_s: f64 = 0.016;
    let mut lag_d_s: f64 = 0.040;
    let mut lag_ramp: f64 = 1.0; // 0.0=EX (present time), 1.0=full interpolation lag_d_s
    let mut ramp_dir: i8 = 0;    // +1=ramping IN (0->1 over 0.9s), -1=ramping OUT (1->0 over 0.45s then hide)
    let mut has_uploaded_flow: bool = false;
    let mut is_idle_static: bool = false;
    let mut static_since: Option<Instant> = None;

    let mut lat_log_t = Instant::now();
    let mut scene_age_sum: f64 = 0.0;
    let mut scene_age_cnt: u64 = 0;
    let mut recv_wait_sum: f64 = 0.0;
    let mut stage_wait_sum: f64 = 0.0;
    let mut stage_wait_cnt: u64 = 0;
    let mut npu_win_sum: f64 = 0.0;
    let mut npu_win_cnt: u64 = 0;
    let mut prev_p_s: f64 = 0.0;
    let mut prev_s_s: f64 = 0.0;
    let mut has_prev_p: bool = false;
    let mut mot_errs: Vec<f64> = Vec::with_capacity(256);
    let mut mot_repeats: u64 = 0;
    let mut mot_early_clamps: u64 = 0;
    let mut mot_evictions: u64 = 0;

    let tex_flow = make_tex(FLOW_W as u32, FLOW_H as u32, DXGI_FORMAT_R16G16B16A16_SNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_USAGE_DYNAMIC, D3D11_CPU_ACCESS_WRITE.0 as u32);
    let srv_flow = unsafe { let mut s = None; device.CreateShaderResourceView(&tex_flow, None, Some(&mut s)).unwrap(); s.unwrap() };
    let tex_mask = make_tex(FLOW_W as u32, FLOW_H as u32, DXGI_FORMAT_R8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_USAGE_DYNAMIC, D3D11_CPU_ACCESS_WRITE.0 as u32);
    let srv_mask = unsafe { let mut s = None; device.CreateShaderResourceView(&tex_mask, None, Some(&mut s)).unwrap(); s.unwrap() };

    // 2-slot pre-refined 480x270 flow & mask MRT targets (1.11 MiB per slot -> switch strictly when S >= t(F1)!)
    const REF_W: u32 = 480;
    const REF_H: u32 = 270;
    let ref_bind = (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32;
    let tex_flow_ref: [ID3D11Texture2D; 2] = std::array::from_fn(|_| {
        make_tex(REF_W, REF_H, DXGI_FORMAT_R16G16B16A16_SNORM, ref_bind, D3D11_USAGE_DEFAULT, 0)
    });
    let rtv_flow_ref: [ID3D11RenderTargetView; 2] = std::array::from_fn(|idx| unsafe {
        let mut r = None; device.CreateRenderTargetView(&tex_flow_ref[idx], None, Some(&mut r)).unwrap(); r.unwrap()
    });
    let srv_flow_ref: [ID3D11ShaderResourceView; 2] = std::array::from_fn(|idx| unsafe {
        let mut s = None; device.CreateShaderResourceView(&tex_flow_ref[idx], None, Some(&mut s)).unwrap(); s.unwrap()
    });
    let tex_mask_ref: [ID3D11Texture2D; 2] = std::array::from_fn(|_| {
        make_tex(REF_W, REF_H, DXGI_FORMAT_R8_UNORM, ref_bind, D3D11_USAGE_DEFAULT, 0)
    });
    let rtv_mask_ref: [ID3D11RenderTargetView; 2] = std::array::from_fn(|idx| unsafe {
        let mut r = None; device.CreateRenderTargetView(&tex_mask_ref[idx], None, Some(&mut r)).unwrap(); r.unwrap()
    });
    let srv_mask_ref: [ID3D11ShaderResourceView; 2] = std::array::from_fn(|idx| unsafe {
        let mut s = None; device.CreateShaderResourceView(&tex_mask_ref[idx], None, Some(&mut s)).unwrap(); s.unwrap()
    });

    if !ready_file.is_empty() {
        let _ = std::fs::write(&ready_file, "READY\n");
    }

    let mut vp_full = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 };
    let vp_down = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: ENC_W as f32, Height: ENC_H as f32, MinDepth: 0.0, MaxDepth: 1.0 };
    let vp_ref = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: REF_W as f32, Height: REF_H as f32, MinDepth: 0.0, MaxDepth: 1.0 };

    let t_start = Instant::now();
    let mut last_cap = t_start;
    let mut last_present = t_start;
    let mut next_adaptive_tick = t_start;
    let mut ema_dt_s: f64 = 1.0 / 45.0;
    let mut predictive_limited = false;
    let mut real_frames: u64 = 0;
    let mut out_frames: u64 = 0;
    let mut fps_win_t = t_start;
    let mut fps_win_real: u64 = 0;
    let mut fps_win_out: u64 = 0;
    let mut disp_real_fps: i32 = 0;
    let mut disp_out_fps: i32 = 0;
    let mut fps_win_gen: u64 = 0;
    let mut fps_win_pred: u64 = 0;
    let mut pred_window: [u64;7] = [0;7];
    let mut pred_total: [u64;7] = [0;7];
    let mut disp_gen_fps: i32 = 0;
    let mut disp_pred_fps: i32 = 0;
    let mut disp_pred_percent: i32 = 0;
    let mut disp_pred_reason: i32 = 1;
    let mut npu_ms_sum: f64 = 0.0;
    let mut npu_samples = std::collections::VecDeque::<f64>::with_capacity(4096);
    let mut source_age_total: f64 = 0.0;
    let mut source_age_count: u64 = 0;
    let mut generated_submitted: u64 = 0;
    let mut present_errors: u64 = 0;
    let mut gpu_ms_sum: f64 = 0.0;
    let mut npu_runs: u64 = 0;
    let mut in_flight: bool = false;
    let mut bgra_pool = vec![0u8; ENC_W * ENC_H * 4];
    let mut flow_pool = vec![0i16; FLOW_H * FLOW_W * 4];
    let mut mask_pool = vec![128u8; FLOW_H * FLOW_W];
    let mut active: bool = !start_hidden;
    let mut window_shown: bool = !start_hidden;
    if start_hidden {
        unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
    }
    let mut split_mode: bool = false;
    let mut menu_open: bool = false;
    let mut menu_was_open = false;
    let mut menu_focus = MenuFocus::new();
    let mut menu_armed = false;
    let mut menu_close_pending = false;
    let mut menu_sel: i32 = 0;
    let mut graph_ring: [f32; 64] = [11.1; 64];
    let mut last_toggle_t = t_start - Duration::from_secs(1);
    let mut last_nav_t = t_start - Duration::from_secs(1);
    let mut prev_pad_combo: bool = false;
    let mut prev_menu_combo: bool = false;
    let mut prev_bench_combo: bool = false;
    let mut comparison: Option<benchmark::Benchmark> = None;
    let mut bench_notice = 0;
    let mut bench_notice_until = t_start;
    let mut warmup_frames: u32 = 0;
    let mut rumble_until: Option<Instant> = None;
    let mut profiles = load_profiles();
    let mut current_game_exe: Option<String> = None;
    let mut last_profile_poll = t_start - Duration::from_secs(2);
    let mut next_update_check = Instant::now() + Duration::from_secs(3);

    let persist_settings = |profiles: &mut BTreeMap<String, ProfileCfg>,
                            current_game_exe: &Option<String>,
                            mode_idx: i32,
                            show_graph: bool,
                            show_fps: i32,
                            use_b1: bool| {
        save_cfg(mode_idx, show_graph, show_fps, use_b1);
        if let Some(exe) = current_game_exe {
            profiles.insert(
                exe.clone(),
                ProfileCfg { mode_idx, show_graph, show_fps, use_b1 },
            );
            save_profiles(profiles);
        }
    };

    let pulse_rumble = |rumble_until: &mut Option<Instant>, strength: u16| {
        unsafe {
            let vib = XINPUT_VIBRATION { wLeftMotorSpeed: strength, wRightMotorSpeed: strength / 2 };
            let _ = XInputSetState(0, &vib);
        }
        *rumble_until = Some(Instant::now() + Duration::from_millis(55));
    };

    // Windows 11 High-Resolution Waitable Timer (~0.5ms precision, 0.0% CPU spin wattage!)
    let hi_timer = unsafe {
        CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0x001F0003).ok()
    };

    let sleep_hr = |dur: Duration, wake_on_npu: bool| {
        if let Some(h) = hi_timer {
            let due_100ns = -((dur.as_nanos() / 100).max(1) as i64);
            unsafe {
                if SetWaitableTimer(h, &due_100ns, 0, None, None, false).is_ok() {
                    if wake_on_npu {
                        if let Some(ev) = npu_event {
                            let handles = [h, ev];
                            WaitForMultipleObjects(&handles, false, INFINITE);
                            return;
                        }
                    }
                    WaitForSingleObject(h, INFINITE);
                    return;
                }
            }
        }
        std::thread::sleep(dur);
    };

    // Register standard Win32 global hotkeys (zero WH_KEYBOARD_LL hook -> cleaner & anti-cheat friendly!)
    let hk_ctrl_alt = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
    let hk_alt = MOD_ALT | MOD_NOREPEAT;
    let hotkeys = [
        (1, hk_ctrl_alt, b'S' as u32), // Ctrl+Alt+S = Toggle FG
        (2, hk_ctrl_alt, b'2' as u32), // Ctrl+Alt+2 = 2X
        (3, hk_ctrl_alt, b'3' as u32), // Ctrl+Alt+3 = 3X
        (4, hk_ctrl_alt, b'Q' as u32), // Ctrl+Alt+Q = Quit
        (5, hk_ctrl_alt, b'C' as u32), // Ctrl+Alt+C = Split compare
        (6, hk_ctrl_alt, b'M' as u32), // Ctrl+Alt+M = In-game Menu
        (11, hk_alt, 0x21),            // Alt+PageUp (VK_PRIOR) = Toggle FG (no Ctrl -> no in-game crouch!)
        (16, hk_alt, 0x22),            // Alt+PageDown (VK_NEXT) = In-game Menu
    ];
    let mut hk_ok = 0usize;
    unsafe {
        for &(id, mods, vk) in &hotkeys {
            if RegisterHotKey(hwnd, id, mods, vk).is_ok() {
                hk_ok += 1;
            }
        }
    }
    eprintln!("[Ally FrameGen] Registered {hk_ok}/{} Win32 hotkeys (Alt+PgUp=toggle, Alt+PgDn=menu, no WH_KEYBOARD_LL)", hotkeys.len());

    eprintln!("[Ally FrameGen] v{} LIVE (mode={mode_idx}, hidden={start_hidden}, has_b1={has_b1_model}, Alt+PgUp=toggle, Alt+PgDn=menu) for {duration_s}s at {width}x{height}!", env!("CARGO_PKG_VERSION"));
    let mut npu_err_streak: u32 = 0;

    let mut should_quit = false;
    loop {
        if should_quit || (duration_s > 0.0 && t_start.elapsed().as_secs_f64() >= duration_s) {
            break;
        }

        // Run update networking outside the frame pipeline, never during timed benchmarks.
        if auto_update_check && duration_s <= 0.0 && !active && !menu_open && Instant::now() >= next_update_check {
            next_update_check = Instant::now() + Duration::from_secs(6 * 60 * 60);
            check_for_updates(hwnd, false);
        }

        // Per-Game Auto-Profiles: poll foreground window .exe once per second (<0.02ms)
        if comparison.is_none() && !menu_open && last_profile_poll.elapsed() >= Duration::from_secs(1) {
            last_profile_poll = Instant::now();
            if let Some(exe) = get_foreground_game_exe() {
                if current_game_exe.as_deref() != Some(exe.as_str()) {
                    if let Some(&prof) = profiles.get(&exe) {
                        if mode_override.is_none() {
                            mode_idx = prof.mode_idx;
                        }
                        show_graph = prof.show_graph;
                        show_fps = prof.show_fps;
                        USE_BLOCK1.store(prof.use_b1 && has_b1_model, Ordering::Relaxed);
                        eprintln!(
                            "[Ally FrameGen] Loaded profile [{exe}]: mode={mode_idx} b1={} graph={show_graph} fps={show_fps}",
                            prof.use_b1 && has_b1_model
                        );
                    } else {
                        eprintln!("[Ally FrameGen] Active game [{exe}] (using global defaults)");
                    }
                    current_game_exe = Some(exe);
                }
            }
        }
        // Pump Win32 messages (tray icon + WM_HOTKEY)
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // Stop gamepad rumble after 55ms pulse
        if let Some(t_end) = rumble_until {
            if Instant::now() >= t_end {
                unsafe {
                    let vib = XINPUT_VIBRATION { wLeftMotorSpeed: 0, wRightMotorSpeed: 0 };
                    let _ = XInputSetState(0, &vib);
                }
                rumble_until = None;
            }
        }

        // If the user Alt-Tabs or another app takes focus after we obtained it,
        // close the menu without taking focus back.
        if menu_open && menu_focus.lost(hwnd) {
            menu_open = false;
        }
        // Native XInput gamepad controls:
        //   View + Menu(Start) = toggle In-Game Menu!
        //   View + R3          = quick toggle FG ON/OFF
        //   When Menu OPEN: DPad Up/Down = select row, Left/Right/A = toggle value, B = close menu
        //   When Menu CLOSED: View + DPad Up/Down = 3x / 2x
        unsafe {
            let mut st = XINPUT_STATE::default();
            if XInputGetState(0, &mut st) == 0 {
                let btns = st.Gamepad.wButtons.0;
                let back = (btns & XINPUT_GAMEPAD_BACK.0) != 0;
                let start = (btns & XINPUT_GAMEPAD_START.0) != 0;
                let r3 = (btns & XINPUT_GAMEPAD_RIGHT_THUMB.0) != 0;
                let up = (btns & XINPUT_GAMEPAD_DPAD_UP.0) != 0;
                let down = (btns & XINPUT_GAMEPAD_DPAD_DOWN.0) != 0;
                let left = (btns & XINPUT_GAMEPAD_DPAD_LEFT.0) != 0;
                let right = (btns & XINPUT_GAMEPAD_DPAD_RIGHT.0) != 0;
                let btn_a = (btns & XINPUT_GAMEPAD_A.0) != 0;
                let btn_b = (btns & XINPUT_GAMEPAD_B.0) != 0;
                let btn_x = (btns & XINPUT_GAMEPAD_X.0) != 0;

                if back && start {
                    if !prev_menu_combo {
                        if menu_open { menu_close_pending = true; }
                        else if !menu_was_open { PENDING_ACTION.store(6, Ordering::Relaxed); }
                        prev_menu_combo = true;
                    }
                } else {
                    prev_menu_combo = false;
                }

                if back && r3 {
                    if !prev_pad_combo && !menu_open && !menu_was_open {
                        PENDING_ACTION.store(1, Ordering::Relaxed);
                        prev_pad_combo = true;
                    }
                } else {
                    prev_pad_combo = false;
                }

                if back && btn_x {
                    if !prev_bench_combo && !menu_open && !menu_was_open && !start && !r3 {
                        PENDING_ACTION.store(9, Ordering::Relaxed);
                    }
                    prev_bench_combo=true;
                } else { prev_bench_combo=false; }

                if menu_open {
                    // Require a neutral opening chord, and wait for release before
                    // restoring focus so the menu's closing press does not fall through.
                    if btns == 0 { menu_armed = true; }
                    if menu_close_pending {
                        if btns == 0 { menu_open = false; }
                    } else if menu_armed && btn_b {
                        menu_close_pending = true;
                    } else if menu_armed && last_nav_t.elapsed() > Duration::from_millis(180) {
                        if up {
                            menu_sel = policy::menu_move(menu_sel,0,-1);
                            last_nav_t = Instant::now();
                            pulse_rumble(&mut rumble_until, 12000);
                        } else if down {
                            menu_sel = policy::menu_move(menu_sel,0,1);
                            last_nav_t = Instant::now();
                            pulse_rumble(&mut rumble_until, 12000);
                        } else if left || right {
                            menu_sel = policy::menu_move(menu_sel,if left {-1} else {1},0);
                            last_nav_t = Instant::now();
                            pulse_rumble(&mut rumble_until, 12000);
                        } else if btn_a || btn_x {
                            last_nav_t = Instant::now();
                            pulse_rumble(&mut rumble_until, 22000);
                            match menu_sel {
                                0 => {
                                    // Menu order: 2X(0) -> 3X(1) -> 4X(5) -> A60(6) -> A72(2) -> A90(3) -> A120(4)
                                    const ORDER: [i32; 7] = [0, 1, 5, 6, 2, 3, 4];
                                    let pos = ORDER.iter().position(|&m| m == mode_idx).unwrap_or(0);
                                    mode_idx = ORDER[if btn_x { (pos + 6) % 7 } else { (pos + 1) % 7 }];
                                }
                                1 => { split_mode = !split_mode; }
                                2 => { show_graph = !show_graph; }
                                3 => { show_fps = if show_fps != 0 { 0 } else { 1 }; }
                                4 => {
                                    autostart_on = set_autostart(!autostart_on);
                                    AUTOSTART_STATE.store(autostart_on, Ordering::Relaxed);
                                }
                                5 => { PENDING_ACTION.store(1, Ordering::Relaxed); }
                                6 => { LATENCY_MODE.fetch_xor(true, Ordering::Relaxed); }
                                7 => {
                                    if has_b1_model {
                                        if ADAPT_QUALITY.load(Ordering::Relaxed) {
                                            ADAPT_QUALITY.store(false, Ordering::Relaxed);
                                            USE_BLOCK1.store(false, Ordering::Relaxed);
                                        } else if USE_BLOCK1.load(Ordering::Relaxed) {
                                            ADAPT_QUALITY.store(true, Ordering::Relaxed);
                                        } else {
                                            USE_BLOCK1.store(true, Ordering::Relaxed);
                                        }
                                    }
                                }
                                _ => {}
                            }
                            let _ = std::fs::write(app_dir().join("next.cfg"), format!(
                                "prediction={}\nadaptive_quality={}\n",
                                LATENCY_MODE.load(Ordering::Relaxed) as u8, ADAPT_QUALITY.load(Ordering::Relaxed) as u8));
                            persist_settings(
                                &mut profiles,
                                &current_game_exe,
                                mode_idx,
                                show_graph,
                                show_fps,
                                USE_BLOCK1.load(Ordering::Relaxed),
                            );
                        }
                    }
                } else if !menu_was_open {
                    if back && up && mode_idx != 1 { PENDING_ACTION.store(3, Ordering::Relaxed); }
                    if back && down && mode_idx != 0 { PENDING_ACTION.store(2, Ordering::Relaxed); }
                }
            } else if menu_close_pending {
                // The controller was disconnected while closing; don't strand focus.
                menu_open = false;
            }
        }

        // Dispatch pending hotkey / gamepad action
        let act = PENDING_ACTION.swap(0, Ordering::Relaxed);
        // Abort before other input changes a setting; user changes take priority.
        if (matches!(act,1|2|3|4|5|6|8|10) || !active || menu_open) && comparison.is_some() {
            bench_notice=finish_comparison(comparison.take().unwrap(),&mut split_mode,false,"settings_or_focus_action");
            bench_notice_until=Instant::now()+Duration::from_secs(5);
            has_prev_p=false;
        }
        match act {
            9 => {
                if let Some(b)=comparison.take() {
                    bench_notice=finish_comparison(b,&mut split_mode,false,"user_canceled");
                    bench_notice_until=Instant::now()+Duration::from_secs(5);
                    has_prev_p=false;
                } else if active && ramp_dir>=0 && !menu_open && duration_s<=0.0 {
                    let original=benchmark::Settings {
                        predictive:LATENCY_MODE.load(Ordering::Relaxed),adaptive:ADAPT_QUALITY.load(Ordering::Relaxed),
                        block1:USE_BLOCK1.load(Ordering::Relaxed),split:split_mode,mode:mode_idx,pipeline:pipeline_mode,two_slots:use_two_slots
                    };
                    comparison=Some(benchmark::Benchmark::new(original,[width,height],current_game_exe.clone()));
                    LATENCY_MODE.store(false,Ordering::Relaxed);
                    ADAPT_QUALITY.store(false,Ordering::Relaxed);
                    split_mode=false;
                    has_prev_p=false;
                    bench_notice=0;
                    pulse_rumble(&mut rumble_until,20000);
                } else {
                    // A tray error message is only triggered by this intentional action.
                    show_msg_box("Ally FrameGen Next", "Enable frame generation and close the menu first. Then press View+X to start the 60-second comparison.", false);
                }
            }
            10 => {
                let dir=app_dir().join("benchmarks");
                let _=std::fs::create_dir_all(&dir);
                let _=std::process::Command::new("explorer.exe").arg(dir).spawn();
            }
            1 => {
                if last_toggle_t.elapsed() > Duration::from_millis(300) {
                    last_toggle_t = Instant::now();
                    if active && ramp_dir >= 0 {
                        // Turning FG OFF: if in interpolation mode & live, smoothly ramp lag_d -> 0 via EX over 0.45s!
                        pulse_rumble(&mut rumble_until, 14000);
                        if menu_open || is_idle_static || warmup_frames > 0 || !window_shown {
                            active = false;
                            ramp_dir = 0;
                            lag_ramp = 1.0;
                            if !menu_open {
                                window_shown = false;
                                unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                            }
                            eprintln!("[Ally FrameGen] Toggled active=false (instant)");
                        } else {
                            ramp_dir = -1;
                            eprintln!("[Ally FrameGen] Ramping FG OFF smoothly (A->EX->Off)...");
                        }
                    } else if active && ramp_dir < 0 {
                        // Cancel ramp-out and ramp back in smoothly
                        pulse_rumble(&mut rumble_until, 26000);
                        ramp_dir = 1;
                        eprintln!("[Ally FrameGen] Reversed ramp -> ON");
                    } else {
                        // Turning FG ON: start at lag_ramp=0.0 (EX, zero backward jump!) and ramp smoothly to 1.0 over 0.9s
                        active = true;
                        lag_ramp = 0.0;
                        ramp_dir = 1;
                        pulse_rumble(&mut rumble_until, 26000);
                        window_shown = false;
                        warmup_frames = 3;
                        capture_gen = capture_gen.wrapping_add(1);
                        stage_pending = [false; 2];
                        flow_slots = [FlowSlot::default(); 2];
                        has_uploaded_flow = false;
                        active_id_b = 0;
                        has_prev_p = false;
                        unsafe {
                            if !menu_open { let _ = ShowWindow(hwnd, SW_HIDE); }
                            dup = None;
                            if let Ok(out) = adapter.EnumOutputs(0) {
                                if let Ok(o1) = out.cast::<IDXGIOutput1>() {
                                    if let Ok(new_dup) = o1.DuplicateOutput(&device) { dup = Some(new_dup); }
                                }
                            }
                        }
                        eprintln!("[Ally FrameGen] Toggled active=true (smooth EX->Interp ramp)");
                    }
                }
            }
            2 => {
                mode_idx = 0;
                pulse_rumble(&mut rumble_until, 18000);
                persist_settings(&mut profiles, &current_game_exe, mode_idx, show_graph, show_fps, USE_BLOCK1.load(Ordering::Relaxed));
                eprintln!("[Ally FrameGen] Mode=2X");
            }
            3 => {
                mode_idx = 1;
                pulse_rumble(&mut rumble_until, 24000);
                persist_settings(&mut profiles, &current_game_exe, mode_idx, show_graph, show_fps, USE_BLOCK1.load(Ordering::Relaxed));
                eprintln!("[Ally FrameGen] Mode=3X");
            }
            4 => { eprintln!("[Ally FrameGen] Exiting on Ctrl+Alt+Q."); should_quit = true; }
            5 => { split_mode = !split_mode; pulse_rumble(&mut rumble_until, 20000); eprintln!("[Ally FrameGen] Split={split_mode}"); }
            8 => { check_for_updates(hwnd, true); }
            7 => {
                autostart_on = set_autostart(!autostart_on);
                AUTOSTART_STATE.store(autostart_on, Ordering::Relaxed);
                eprintln!("[Ally FrameGen] Autostart={autostart_on}");
            }
            6 => {
                if last_toggle_t.elapsed() > Duration::from_millis(250) {
                    menu_open = !menu_open;
                    last_toggle_t = Instant::now();
                    pulse_rumble(&mut rumble_until, 20000);
                    if menu_open && !active {
                        window_shown = false;
                        warmup_frames = 1;
                        unsafe {
                            dup = None;
                            if let Ok(out) = adapter.EnumOutputs(0) {
                                if let Ok(o1) = out.cast::<IDXGIOutput1>() {
                                    if let Ok(new_dup) = o1.DuplicateOutput(&device) { dup = Some(new_dup); }
                                }
                            }
                        }
                    }
                    eprintln!("[Ally FrameGen] Menu open={menu_open}");
                }
            }
            _ => {}
        }
        if let Some(b)=comparison.as_mut() {
            if b.tick() {
                if b.phase!=benchmark::Phase::Finished {
                    LATENCY_MODE.store(b.phase.predictive(),Ordering::Relaxed);
                    has_prev_p=false;
                }
            }
        }
        if comparison.as_ref().map(|b|b.phase==benchmark::Phase::Finished).unwrap_or(false) {
            bench_notice=finish_comparison(comparison.take().unwrap(),&mut split_mode,true,"completed");
            bench_notice_until=Instant::now()+Duration::from_secs(8);
            has_prev_p=false;
            pulse_rumble(&mut rumble_until,20000);
        }
        if menu_open != menu_was_open {
            if menu_open {
                menu_armed = false;
                menu_close_pending = false;
                menu_focus.begin(hwnd, focus_menu_enabled);
            } else {
                menu_focus.end(hwnd);
                menu_close_pending = false;
                last_nav_t = Instant::now();
                if !active {
                    window_shown = false;
                    unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                }
            }
            menu_was_open = menu_open;
        }
        if menu_open {
            menu_focus.activate_if_visible(hwnd, window_shown);
        }
        if should_quit {
            break;
        }
        if !active && !menu_open {
            // True 0% GPU/NPU Idle: release Desktop Duplication handle so DWM has zero capture overhead!
            if dup.is_some() {
                dup = None;
            }
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }

        // Update Lossless-Scaling-style FPS counter every 0.5s
        let win_dt = fps_win_t.elapsed().as_secs_f64();
        if win_dt >= 0.5 {
            disp_real_fps = ((fps_win_real as f64) / win_dt).round() as i32;
            disp_out_fps = ((fps_win_out as f64) / win_dt).round() as i32;
            disp_gen_fps = (fps_win_gen as f64 / win_dt).round() as i32;
            disp_pred_fps = (fps_win_pred as f64 / win_dt).round() as i32;
            let attempts: u64 = pred_window.iter().sum();
            disp_pred_percent = if attempts>0 { (100*pred_window[0]/attempts) as i32 } else {0};
            disp_pred_reason = (1..7).max_by_key(|&i| pred_window[i]).filter(|&i| pred_window[i]>0).unwrap_or(1) as i32;
            fps_win_gen=0; fps_win_pred=0; pred_window=[0;7];
            fps_win_t = Instant::now();
            fps_win_real = 0;
            fps_win_out = 0;
        }

        // Acquire next desktop frame: 0ms non-blocking so the unified fractional clock NEVER stalls or drops game frames!
        let acq_timeout = 0u32;
        let mut acquired_slot: usize = 0;
        let mut acquired_qpc_raw: i64 = 0;
        let acquired = unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut res: Option<IDXGIResource> = None;
            let hr = if let Some(ref d) = dup {
                d.AcquireNextFrame(acq_timeout, &mut info, &mut res)
            } else {
                Err(DXGI_ERROR_ACCESS_LOST.into())
            };
            if hr.is_ok() {
                let has_new_pixels = info.AccumulatedFrames > 0;
                if has_new_pixels {
                    acquired_qpc_raw = info.LastPresentTime;
                    if let Some(r) = res {
                        let src_tex: ID3D11Texture2D = r.cast().unwrap();
                        let mut sd = D3D11_TEXTURE2D_DESC::default();
                        src_tex.GetDesc(&mut sd);
                        if sd.Width != width || sd.Height != height {
                            eprintln!("[DX11] Resolution changed {}x{} -> {}x{}, resizing SwapChain & ring!", width, height, sd.Width, sd.Height);
                            width = sd.Width;
                            height = sd.Height;
                            t_ring = std::array::from_fn(|_| {
                                make_tex(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_USAGE_DEFAULT, 0)
                            });
                            srv_ring = std::array::from_fn(|idx| {
                                let mut s = None;
                                device.CreateShaderResourceView(&t_ring[idx], None, Some(&mut s)).unwrap();
                                s.unwrap()
                            });
                            ctx.OMSetRenderTargets(None, None);
                            drop(rtv_back);
                            let _ = swap_chain.ResizeBuffers(3, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(sc_flags as i32));
                            let bb: ID3D11Texture2D = swap_chain.GetBuffer(0).unwrap();
                            let mut new_rtv = None;
                            device.CreateRenderTargetView(&bb, None, Some(&mut new_rtv)).unwrap();
                            rtv_back = new_rtv.unwrap();
                            vp_full = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 };
                            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, width as i32, height as i32, SWP_NOACTIVATE | SWP_HIDEWINDOW);
                            window_shown = false;
                            warmup_frames = 3;
                            capture_gen = capture_gen.wrapping_add(1);
                            stage_pending = [false; 2];
                            flow_slots = [FlowSlot::default(); 2];
                            has_uploaded_flow = false;
                            active_id_b = 0;
                            has_prev_p = false;
                        }
                        let slot = ring_wr;
                        ring_wr = (ring_wr + 1) & 3;
                        ctx.CopyResource(&t_ring[slot], &src_tex);
                        acquired_slot = slot;
                    }
                }
                if let Some(ref d) = dup { let _ = d.ReleaseFrame(); }
                has_new_pixels
            } else {
                if hr == Err(DXGI_ERROR_ACCESS_LOST.into()) {
                    eprintln!("[DX11] DXGI_ERROR_ACCESS_LOST -> hiding overlay, dropping dup, re-enumerating output...");
                    let _ = ShowWindow(hwnd, SW_HIDE);
                    window_shown = false;
                    dup = None;
                    capture_gen = capture_gen.wrapping_add(1);
                    stage_pending = [false; 2];
                    flow_slots = [FlowSlot::default(); 2];
                    has_uploaded_flow = false;
                    active_id_b = 0;
                    has_prev_p = false;
                    std::thread::sleep(Duration::from_millis(250));
                    if let Ok(out) = adapter.EnumOutputs(0) {
                        if let Ok(desc) = out.GetDesc() {
                            let nw = (desc.DesktopCoordinates.right - desc.DesktopCoordinates.left) as u32;
                            let nh = (desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top) as u32;
                            if nw > 0 && nh > 0 && (nw != width || nh != height) {
                                eprintln!("[DX11] Mode switched {}x{} -> {}x{}, resizing before re-dup!", width, height, nw, nh);
                                width = nw; height = nh;
                                t_ring = std::array::from_fn(|_| {
                                    make_tex(width, height, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_BIND_SHADER_RESOURCE.0 as u32, D3D11_USAGE_DEFAULT, 0)
                                });
                                srv_ring = std::array::from_fn(|idx| {
                                    let mut s = None;
                                    device.CreateShaderResourceView(&t_ring[idx], None, Some(&mut s)).unwrap();
                                    s.unwrap()
                                });
                                ctx.OMSetRenderTargets(None, None);
                                drop(rtv_back);
                                let _ = swap_chain.ResizeBuffers(3, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(sc_flags as i32));
                                let bb: ID3D11Texture2D = swap_chain.GetBuffer(0).unwrap();
                                let mut new_rtv = None;
                                device.CreateRenderTargetView(&bb, None, Some(&mut new_rtv)).unwrap();
                                rtv_back = new_rtv.unwrap();
                                vp_full = D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 };
                                let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, width as i32, height as i32, SWP_NOACTIVATE | SWP_HIDEWINDOW);
                            }
                        }
                        if let Ok(o1) = out.cast::<IDXGIOutput1>() {
                            if let Ok(new_dup) = o1.DuplicateOutput(&device) {
                                dup = Some(new_dup);
                                warmup_frames = 3;
                                eprintln!("[DX11] Desktop Duplication recovered at {}x{}!", width, height);
                            }
                        }
                    }
                }
                false
            }
        };

        if acquired {
            let now = Instant::now();
            let now_qpc = qpc_now_s();
            let src_qpc = if acquired_qpc_raw > 0 {
                let lp = qpc_raw_to_s(acquired_qpc_raw);
                let age = now_qpc - lp;
                if age >= 0.0 && age < 0.200 { lp } else { now_qpc }
            } else {
                now_qpc
            };
            let raw_dt = now.duration_since(last_cap).as_secs_f64();
            if raw_dt > 0.200 && real_frames > 0 {
                // Game hitch / pause (>200ms): start new generation so we NEVER warp across a freeze or pollute EMA!
                capture_gen = capture_gen.wrapping_add(1);
                stage_pending = [false; 2];
                flow_slots = [FlowSlot::default(); 2];
                active_id_b = 0;
                has_prev_p = false;
                next_adaptive_tick = now;
            } else {
                let dt = raw_dt.clamp(0.008, 0.100);
                ema_dt_s = ema_dt_s * 0.78 + dt * 0.22;
            }
            last_cap = now;
            real_frames += 1;
            fps_win_real += 1;
            if let Some(b)=comparison.as_mut(){b.capture();}

            ring_id[acquired_slot] = real_frames;
            ring_gen[acquired_slot] = capture_gen;
            ring_t[acquired_slot] = now;
            ring_qpc_s[acquired_slot] = src_qpc;
            fallback_slot = acquired_slot;
            fallback_qpc = src_qpc;

            if active {
                // Enqueue async GPU Downscale F_k -> d_ring[acquired_slot] -> stage_tex[stage_wr]
                let t_g0 = Instant::now();
                let sw = stage_wr;
                stage_wr ^= 1;
                unsafe {
                    ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None]));
                    ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                    ctx.VSSetShader(&vs, None);
                    ctx.PSSetShader(&ps_down, None);
                    ctx.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                    ctx.PSSetShaderResources(0, Some(&[Some(srv_ring[acquired_slot].clone())]));
                    ctx.RSSetViewports(Some(&[vp_down]));
                    ctx.OMSetRenderTargets(Some(&[Some(rtv_d_ring[acquired_slot].clone())]), None);
                    ctx.Draw(3, 0);
                    ctx.OMSetRenderTargets(None, None);
                    ctx.CopyResource(&stage_tex[sw], &d_ring[acquired_slot]);
                    if pipeline_mode == 2 {
                        // Experiment B: flush once after CopyResource so GPU starts DMA immediately!
                        ctx.Flush();
                    }
                }
                gpu_ms_sum += t_g0.elapsed().as_secs_f64() * 1000.0;
                stage_id[sw] = real_frames;
                stage_gen[sw] = capture_gen;
                stage_t[sw] = now;
                stage_pending[sw] = true;
            }

            if warmup_frames > 0 {
                warmup_frames -= 1;
            }
        }

        // Experiment A (pipeline_mode >= 1): poll NPU completion OUTSIDE `if acquired` on every loop tick!
        // Baseline (pipeline_mode == 0): only poll inside `if acquired`.
        if active && in_flight && (pipeline_mode >= 1 || acquired) {
            if let Ok(mut res) = rx_out.try_recv() {
                in_flight = false;
                let recv_wait_ms = res.done_at.elapsed().as_secs_f64() * 1000.0;
                std::mem::swap(&mut bgra_pool, &mut res.bgra_recycled);
                let recycle_flow = res.flow_i16;
                let recycle_mask = res.mask_u8;

                if let Some(err) = res.error {
                    npu_err_streak += 1;
                    eprintln!("[Ally FrameGen] Inference error ({npu_err_streak}/5): {err}");
                    if npu_err_streak >= 5 {
                        active = false;
                        ramp_dir = 0;
                        lag_ramp = 1.0;
                        window_shown = false;
                        unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                        show_msg_box(
                            "Ally FrameGen — Inference Error",
                            &format!("NPU inference failed repeatedly and FrameGen was paused:\n\n{err}\n\nYour game remains running. Check that the ONNX models match this version of Ally FrameGen."),
                            true,
                        );
                        npu_err_streak = 0;
                    }
                } else {
                    npu_err_streak = 0;
                }

                if res.gen == capture_gen && res.ready {
                    is_idle_static = res.is_static;
                    if res.is_static {
                        static_since.get_or_insert_with(Instant::now);
                    } else {
                        static_since = None;
                    }
                    let find_slot = |gid: u64, fid: u64| -> Option<usize> {
                        (0..4).find(|&s| ring_gen[s] == gid && ring_id[s] == fid && fid > 0)
                    };
                    if res.is_static {
                        if let Some(sb) = find_slot(res.gen, res.pair_b) {
                            if ring_qpc_s[sb] >= fallback_qpc {
                                fallback_slot = sb;
                                fallback_qpc = ring_qpc_s[sb];
                            }
                            active_id_b = active_id_b.max(res.pair_b);
                        }
                    } else if let (Some(sa), Some(sb)) = (find_slot(res.gen, res.pair_a), find_slot(res.gen, res.pair_b)) {
                        if res.pair_b >= active_id_b {
                            npu_ms_sum += res.npu_ms;
                            if npu_samples.len() == 4096 { npu_samples.pop_front(); }
                            npu_samples.push_back(res.npu_ms);
                            npu_runs += 1;
                            npu_win_sum += res.npu_ms;
                            npu_win_cnt += 1;
                            recv_wait_sum += recv_wait_ms;

                            // Pick free flow_ref slot (never overwrite currently displaying slot in 2-slot mode!)
                            let wr_f = if !use_two_slots {
                                0
                            } else if !flow_slots[0].valid {
                                0
                            } else if !flow_slots[1].valid {
                                1
                            } else {
                                last_disp_flow_slot ^ 1
                            };

                            unsafe {
                                let mut m_f = D3D11_MAPPED_SUBRESOURCE::default();
                                ctx.Map(&tex_flow, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m_f)).unwrap();
                                let f_pitch = m_f.RowPitch as usize;
                                for y in 0..FLOW_H {
                                    std::ptr::copy_nonoverlapping(
                                        recycle_flow.as_ptr().add(y * FLOW_W * 4) as *const u8,
                                        (m_f.pData as *mut u8).add(y * f_pitch),
                                        FLOW_W * 8,
                                    );
                                }
                                ctx.Unmap(&tex_flow, 0);

                                let mut m_m = D3D11_MAPPED_SUBRESOURCE::default();
                                ctx.Map(&tex_mask, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m_m)).unwrap();
                                let m_pitch = m_m.RowPitch as usize;
                                for y in 0..FLOW_H {
                                    std::ptr::copy_nonoverlapping(
                                        recycle_mask.as_ptr().add(y * FLOW_W),
                                        (m_m.pData as *mut u8).add(y * m_pitch),
                                        FLOW_W,
                                    );
                                }
                                ctx.Unmap(&tex_mask, 0);

                                // Unbind SRVs (t0..t5) before binding flow_ref[wr_f] / d_ring as RTV (avoids D3D11 SRV/RTV hazard!)
                                ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None]));
                                ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                                ctx.VSSetShader(&vs, None);
                                ctx.PSSetShader(&ps_refine, None);
                                ctx.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                                ctx.PSSetShaderResources(0, Some(&[
                                    Some(srv_d_ring[sa].clone()), Some(srv_d_ring[sb].clone()),
                                    Some(srv_flow.clone()), Some(srv_mask.clone()),
                                ]));
                                ctx.RSSetViewports(Some(&[vp_ref]));
                                ctx.OMSetRenderTargets(Some(&[Some(rtv_flow_ref[wr_f].clone()), Some(rtv_mask_ref[wr_f].clone())]), None);
                                ctx.Draw(3, 0);
                                ctx.OMSetRenderTargets(None, None);
                            }
                            flow_slots[wr_f] = FlowSlot {
                                valid: true,
                                gen: res.gen,
                                id_a: res.pair_a,
                                id_b: res.pair_b,
                                slot_a: sa,
                                slot_b: sb,
                                qpc_a: ring_qpc_s[sa],
                                qpc_b: ring_qpc_s[sb],
                                scene_cut: res.scene_cut,
                            };
                            active_id_b = res.pair_b;
                            let raw_pipe_s = qpc_now_s() - ring_qpc_s[sb];
                            if let Some(b)=comparison.as_mut(){b.motion(res.npu_ms,raw_pipe_s*1000.0);}
                            let pipe_s = raw_pipe_s.clamp(0.005, 0.100);
                            ema_pipe_s = ema_pipe_s * 0.85 + pipe_s * 0.15;
                            let target_d = (ema_dt_s + ema_pipe_s + 0.002).clamp(0.015, 0.160);
                            lag_d_s = if has_uploaded_flow { lag_d_s * 0.95 + target_d * 0.05 } else { target_d };
                            has_uploaded_flow = true;
                        }
                    }
                }
                flow_pool = recycle_flow;
                mask_pool = recycle_mask;
            }
        }

        // Experiment B (pipeline_mode == 2): poll pending staging slot OUTSIDE `if acquired`!
        // Baseline / Experiment A (pipeline_mode <= 1): read previous staging slot inside `if acquired` only.
        if active && !in_flight && (pipeline_mode == 2 || acquired) {
            let pick_slot = if pipeline_mode == 2 {
                // Pick the newest pending slot of current generation
                match (stage_pending[0] && stage_gen[0] == capture_gen, stage_pending[1] && stage_gen[1] == capture_gen) {
                    (true, true) => Some(if stage_id[0] >= stage_id[1] { 0 } else { 1 }),
                    (true, false) => Some(0),
                    (false, true) => Some(1),
                    (false, false) => None,
                }
            } else {
                // Previous staging slot (the one NOT just written on this acquire)
                let prev_s = stage_wr;
                if stage_pending[prev_s] && stage_gen[prev_s] == capture_gen { Some(prev_s) } else { None }
            };
            if let Some(sr) = pick_slot {
                let mapped_ok = unsafe {
                    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                    let hr = ctx.Map(&stage_tex[sr], 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut mapped));
                    if hr.is_ok() {
                        let pitch = mapped.RowPitch as usize;
                        let src_ptr = mapped.pData as *const u8;
                        for y in 0..ENC_H {
                            std::ptr::copy_nonoverlapping(
                                src_ptr.add(y * pitch),
                                bgra_pool.as_mut_ptr().add(y * ENC_W * 4),
                                ENC_W * 4,
                            );
                        }
                        ctx.Unmap(&stage_tex[sr], 0);
                        true
                    } else {
                        false
                    }
                };
                if mapped_ok {
                    let sent_id = stage_id[sr];
                    let sent_gen = stage_gen[sr];
                    // Clear all pending staging slots <= sent_id in same generation (strict monotonic NPU input!)
                    for k in 0..2 {
                        if stage_pending[k] && stage_gen[k] == sent_gen && stage_id[k] <= sent_id {
                            stage_pending[k] = false;
                        }
                    }
                    stage_wait_sum += stage_t[sr].elapsed().as_secs_f64() * 1000.0;
                    stage_wait_cnt += 1;
                    if bgra_pool.len() != ENC_W * ENC_H * 4 { bgra_pool.resize(ENC_W * ENC_H * 4, 0); }
                    if flow_pool.len() != FLOW_H * FLOW_W * 4 { flow_pool.resize(FLOW_H * FLOW_W * 4, 0); }
                    if mask_pool.len() != FLOW_H * FLOW_W { mask_pool.resize(FLOW_H * FLOW_W, 128); }
                    let send_bgra = std::mem::take(&mut bgra_pool);
                    let send_flow = std::mem::take(&mut flow_pool);
                    let send_mask = std::mem::take(&mut mask_pool);
                    if tx_in.send((sent_gen, sent_id, send_bgra, send_flow, send_mask)).is_ok() {
                        in_flight = true;
                    }
                }
            }
        }

        // UNIFIED Fractional-Clock Pacing for ALL modes (2X / 3X / A72 / A90 / A120):
        // Decoupled smooth clock absorbs uneven UE5 frametimes (zero 1.9ms/30ms sawtooth spikes, zero 30/60 runaway!).
        if warmup_frames == 0 && (has_uploaded_flow || !active || real_frames > 0) {
            let base_fps = (1.0 / ema_dt_s).clamp(12.0, 120.0);
            let static_throttle = active
                && is_idle_static
                && !menu_open
                && static_since.map(|t| t.elapsed() >= Duration::from_millis(600)).unwrap_or(false);
            let target_fps: f64 = if !active {
                base_fps.clamp(24.0, 60.0)
            } else if static_throttle {
                // Confirmed static screen (>0.6s, pause/map/inventory): throttle repeated Presents to 30Hz (saves ~70% GPU idle draw)
                // while keeping DXGI capture + XInput polling responsive (<=4ms wakeup)!
                30.0
            } else {
                match mode_idx {
                    0 => (base_fps * 2.0).clamp(24.0, 120.0),
                    1 => (base_fps * 3.0).clamp(36.0, 120.0),
                    5 => (base_fps * 4.0).clamp(48.0, 120.0),
                    6 => 60.0,
                    2 => 72.0,
                    3 => 90.0,
                    _ => 120.0,
                }
            };
            let target_fps = if active && !static_throttle && matches!(mode_idx, 2 | 3 | 4 | 6)
                && ema_pipe_s > ema_dt_s * 0.8 {
                target_fps.min((base_fps * 1.5).max(base_fps))
            } else { target_fps };
            let prediction_active = LATENCY_MODE.load(Ordering::Relaxed) && active && ramp_dir >= 0;
            predictive_limited = prediction_active && policy::predictive_load_limited(predictive_limited, ema_pipe_s, ema_dt_s);
            // The selected multiplier remains a ceiling, not a promise of useful new frames.
            let target_fps = if predictive_limited && !static_throttle {
                target_fps.min((base_fps * 2.0).clamp(24.0,120.0))
            } else { target_fps };
            let target_dt = Duration::from_secs_f64(1.0 / target_fps);
            let now = Instant::now();
            if now >= next_adaptive_tick {
                let ft_ms = (now.duration_since(last_present).as_secs_f64() * 1000.0).clamp(0.5, 40.0) as f32;
                if !static_throttle {
                    graph_ring.copy_within(1..64, 0);
                    graph_ring[63] = ft_ms;
                }

                // Update smooth EX <-> Interp lag ramp on enable/disable (zero backward jump / zero disable snap!)
                let tick_dt_s = (ft_ms as f64 / 1000.0).clamp(0.001, 0.050);
                if ramp_dir > 0 && window_shown {
                    lag_ramp = (lag_ramp + tick_dt_s / 0.90).min(1.0);
                    if lag_ramp >= 1.0 {
                        ramp_dir = 0;
                    }
                } else if ramp_dir < 0 {
                    lag_ramp = (lag_ramp - tick_dt_s / 0.45).max(0.0);
                    if lag_ramp <= 0.0 {
                        active = false;
                        ramp_dir = 0;
                        lag_ramp = 1.0;
                        if !menu_open {
                            window_shown = false;
                            unsafe { let _ = ShowWindow(hwnd, SW_HIDE); }
                            eprintln!("[Ally FrameGen] Smooth ramp-out complete (active=false)");
                            continue;
                        }
                        eprintln!("[Ally FrameGen] Smooth ramp-out complete (active=false, menu open)");
                    }
                }

                // Unified QPC Scene Timeline (S = now_s - eff_lag) + 2-slot pair selection with ring-eviction check!
                let now_s = qpc_now_s();
                let eff_lag = lag_d_s * lag_ramp;
                let s_now = now_s - eff_lag;
                let n_slots = if use_two_slots { 2 } else { 1 };
                let mut alive: [bool; 2] = [false; 2];
                for idx in 0..n_slots {
                    let fs = flow_slots[idx];
                    if fs.valid && fs.gen == capture_gen {
                        let ok_a = ring_gen[fs.slot_a] == fs.gen && ring_id[fs.slot_a] == fs.id_a;
                        let ok_b = ring_gen[fs.slot_b] == fs.gen && ring_id[fs.slot_b] == fs.id_b;
                        if ok_a && ok_b {
                            alive[idx] = true;
                        } else {
                            flow_slots[idx].valid = false;
                            mot_evictions += 1;
                        }
                    }
                }

                // Select pair by S: prefer [qpc_a, qpc_b) containing S (latest qpc_a on overlap)
                let mut chosen: Option<usize> = None;
                for idx in 0..n_slots {
                    if alive[idx] && flow_slots[idx].qpc_a <= s_now && s_now < flow_slots[idx].qpc_b {
                        chosen = match chosen {
                            Some(prev) if flow_slots[prev].qpc_a > flow_slots[idx].qpc_a => Some(prev),
                            _ => Some(idx),
                        };
                    }
                }
                if chosen.is_none() {
                    // Gap / out-of-range rule: prefer latest alive pair with qpc_b <= s_now (hold qpc_b, NEVER jump forward!).
                    let mut best_past: Option<usize> = None;
                    let mut best_earliest: Option<usize> = None;
                    for idx in 0..n_slots {
                        if !alive[idx] { continue; }
                        if flow_slots[idx].qpc_b <= s_now {
                            best_past = match best_past {
                                Some(p) if flow_slots[p].qpc_b >= flow_slots[idx].qpc_b => Some(p),
                                _ => Some(idx),
                            };
                        }
                        best_earliest = match best_earliest {
                            Some(p) if flow_slots[p].qpc_a <= flow_slots[idx].qpc_a => Some(p),
                            _ => Some(idx),
                        };
                    }
                    chosen = best_past.or(best_earliest);
                }

                // Latest alive flow slot (used for EX120 and for seamless EX <-> Interp ramp bridging!)
                let mut best_latest: Option<usize> = None;
                for idx in 0..n_slots {
                    if !alive[idx] { continue; }
                    best_latest = match best_latest {
                        Some(p) if flow_slots[p].qpc_b >= flow_slots[idx].qpc_b => Some(p),
                        _ => Some(idx),
                    };
                }

                let use_ex_bridge = ramp_dir != 0 && best_latest.map(|fi| s_now > flow_slots[fi].qpc_b).unwrap_or(false);

                let predictive = LATENCY_MODE.load(Ordering::Relaxed) && active && ramp_dir >= 0;
                let mut pred_status: usize = policy::PredictionReject::NoPair as usize;
                let (disp_sa, disp_sb, disp_fslot, alpha, mode, p_now) = if predictive {
                    if let Some(fi) = best_latest {
                        let fs = flow_slots[fi];
                        match policy::prediction_fraction(now_s, fs.qpc_a, fs.qpc_b, fallback_qpc, fs.scene_cut, is_idle_static) {
                            Ok(beta) => {
                                pred_status=0;
                                last_disp_flow_slot = fi;
                                (fs.slot_a, fs.slot_b, fi, beta, 3, fs.qpc_b)
                            }
                            Err(reason) => {
                                pred_status=reason as usize;
                                (fallback_slot, fallback_slot, fi, 1.0, 1, fallback_qpc)
                            }
                        }
                    } else {
                        (fallback_slot, fallback_slot, 0, 1.0, 1, fallback_qpc)
                    }
                } else if use_ex_bridge {
                    // Brief forward extrapolation bridge ONLY during smooth enable/disable ramp!
                    if let Some(fi) = best_latest {
                        last_disp_flow_slot = fi;
                        let fs = flow_slots[fi];
                        let (base_slot, base_qpc) = if s_now >= fallback_qpc {
                            (fallback_slot, fallback_qpc)
                        } else {
                            (fs.slot_b, fs.qpc_b)
                        };
                        let elapsed = (s_now - base_qpc).max(0.0);
                        let beta = (elapsed / ema_dt_s.max(0.008)).clamp(0.0, 0.90) as f32;
                        let prev_sa = if fs.slot_a != base_slot { fs.slot_a } else { fs.slot_b };
                        if !active || is_idle_static || fs.scene_cut || beta <= 0.04
                            || (base_qpc-fs.qpc_b).abs() > 0.0005 {
                            (prev_sa, base_slot, fi, 1.0, 1, base_qpc)
                        } else {
                            (prev_sa, base_slot, fi, beta, 3, base_qpc + elapsed)
                        }
                    } else {
                        (fallback_slot, fallback_slot, 0, 1.0, 1, fallback_qpc)
                    }
                } else if let Some(fi) = chosen {
                    last_disp_flow_slot = fi;
                    let fs = flow_slots[fi];
                    let span = (fs.qpc_b - fs.qpc_a).max(0.0);
                    let a = if span > 0.004 && span < 0.120 {
                        if s_now < fs.qpc_a {
                            mot_early_clamps += 1;
                        }
                        ((s_now - fs.qpc_a) / span).clamp(0.0, 1.0) as f32
                    } else {
                        1.0
                    };
                    let mut m = if !active || is_idle_static || fs.scene_cut || a >= 0.96 {
                        1
                    } else if a <= 0.04 {
                        2
                    } else {
                        0
                    };
                    let mut p = match m {
                        2 => fs.qpc_a,
                        1 => fs.qpc_b,
                        _ => fs.qpc_a + (a as f64) * span,
                    };
                    // Strict intra-generation monotonic P guard (honest P == chosen texture QPC!)
                    // Only enforce during steady-state interpolation (ramp_dir == 0); never jump to fallback_qpc
                    // (which is ~66ms ahead of s_now and would create an infinite feedback lock!).
                    if ramp_dir == 0 && has_prev_p && p < prev_p_s - 0.0005 {
                        m = 1;
                        p = fs.qpc_b;
                        (fs.slot_a, fs.slot_b, fi, 1.0, m, p)
                    } else {
                        (fs.slot_a, fs.slot_b, fi, a, m, p)
                    }
                } else {
                    has_prev_p = false;
                    (fallback_slot, fallback_slot, 0, 1.0, 1, fallback_qpc)
                };

                if ADAPT_QUALITY.load(Ordering::Relaxed) {
                    // Base this decision on the measured completed pipeline, not advertised NPU TOPS.
                    let use_b1 = policy::adaptive_refinement(USE_BLOCK1.load(Ordering::Relaxed), has_b1_model, ema_pipe_s, ema_dt_s);
                    USE_BLOCK1.store(use_b1, Ordering::Relaxed);
                }
                let cur_flags = (if USE_BLOCK1.load(Ordering::Relaxed) { 1 } else { 0 })
                    | (if active { 2 } else { 0 })
                    | (if show_graph { 8 } else { 0 })
                    | (if autostart_on { 16 } else { 0 })
                    | (if LATENCY_MODE.load(Ordering::Relaxed) { 32 } else { 0 })
                    | (if ADAPT_QUALITY.load(Ordering::Relaxed) { 64 } else { 0 })
                    | (if has_b1_model { 128 } else { 0 })
                    | (if menu_open && menu_focus.focused(hwnd) { 256 } else { 0 });

                if active {
                    let true_age_ms = ((now_s - p_now) * 1000.0).max(0.0);
                    scene_age_sum += true_age_ms;
                    source_age_total += true_age_ms;
                    source_age_count += 1;
                    scene_age_cnt += 1;
                    if has_prev_p {
                        let dp = p_now - prev_p_s;
                        let ds = s_now - prev_s_s;
                        let err_ms = (dp - ds).abs() * 1000.0;
                        if mot_errs.len() < 512 {
                            mot_errs.push(err_ms);
                        }
                        if !is_idle_static && dp.abs() < 0.0005 {
                            mot_repeats += 1;
                        }
                    }
                    if use_ex_bridge || predictive {
                        // Do not poison steady-state interpolation monotonic guard with extrapolated future P
                        has_prev_p = false;
                    } else if chosen.is_some() {
                        prev_p_s = p_now;
                        prev_s_s = s_now;
                        has_prev_p = true;
                    }
                }

                unsafe {
                    ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None]));
                    ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
                    ctx.VSSetShader(&vs, None);
                    ctx.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
                    ctx.OMSetRenderTargets(Some(&[Some(rtv_back.clone())]), None);
                    ctx.RSSetViewports(Some(&[vp_full]));
                    ctx.PSSetShader(if mode == 1 || mode == 2 { &ps_copy } else { &ps_warp }, None);
                    ctx.PSSetConstantBuffers(0, Some(&[Some(cb.clone())]));
                    ctx.PSSetShaderResources(0, Some(&[
                        Some(srv_ring[disp_sa].clone()), Some(srv_ring[disp_sb].clone()),
                        Some(srv_flow_ref[disp_fslot].clone()), Some(srv_mask_ref[disp_fslot].clone()),
                        Some(srv_d_ring[disp_sa].clone()), Some(srv_d_ring[disp_sb].clone()),
                        Some(srv_font.clone()),
                    ]));
                    let mut m_cb = D3D11_MAPPED_SUBRESOURCE::default();
                    ctx.Map(&cb, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m_cb)).unwrap();
                    *(m_cb.pData as *mut ParamsCB) = ParamsCB {
                        res: [width as f32, height as f32],
                        mode,
                        show_fps,
                        real_fps: disp_real_fps,
                        out_fps: disp_out_fps,
                        alpha,
                        mode_idx,
                        split_mode: if split_mode { 1 } else { 0 },
                        menu_open: if menu_open { 1 } else { 0 },
                        menu_sel,
                        flags: cur_flags,
                        gen_fps: disp_gen_fps,
                        pred_fps: disp_pred_fps,
                        pred_reason: disp_pred_reason,
                        pred_percent: disp_pred_percent,
                        bench_phase: comparison.as_ref().map(|b|b.phase as i32).unwrap_or_else(||if Instant::now()<bench_notice_until {bench_notice}else{0}),
                        bench_seconds: comparison.as_ref().map(|b|b.remaining()).unwrap_or(0),
                        bench_pad0: 0,
                        bench_pad1: 0,
                        graph: graph_ring,
                    };
                    ctx.Unmap(&cb, 0);
                    ctx.Draw(3, 0);
                    if swap_chain.Present(0, present_flags).is_ok() {
                        out_frames += 1;
                        fps_win_out += 1;
                        if mode == 0 || mode == 3 { generated_submitted += 1; fps_win_gen += 1; }
                        if predictive {
                            pred_window[pred_status] += 1;
                            pred_total[pred_status] += 1;
                            if pred_status == 0 { fps_win_pred += 1; }
                        }
                        if let Some(b)=comparison.as_mut(){
                            let id=ring_id[if mode==2 {disp_sa}else{disp_sb}];
                            b.present(mode,if predictive {Some(pred_status)}else{None},id,((now_s-p_now)*1000.0).max(0.0),Instant::now());
                        }
                    } else {
                        present_errors += 1;
                        if let Some(b)=comparison.as_mut(){b.present_error();}
                    }
                    if !window_shown && (active || menu_open) {
                        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, width as i32, height as i32, SWP_NOACTIVATE | SWP_SHOWWINDOW);
                        window_shown = true;
                    }
                }
                last_present = Instant::now();

                next_adaptive_tick = now + policy::next_present_delay(target_dt, now.saturating_duration_since(next_adaptive_tick));

                if lat_log_t.elapsed() >= Duration::from_secs(2) && scene_age_cnt > 0 {
                    let pname = match pipeline_mode { 0 => "BASE", 1 => "EXP_A", _ => "EXP_AB" };
                    let avg_age = scene_age_sum / scene_age_cnt as f64;
                    let avg_npu_w = if npu_win_cnt > 0 { npu_win_sum / npu_win_cnt as f64 } else { 0.0 };
                    let avg_recv_w = if npu_win_cnt > 0 { recv_wait_sum / npu_win_cnt as f64 } else { 0.0 };
                    let avg_stage_w = if stage_wait_cnt > 0 { stage_wait_sum / stage_wait_cnt as f64 } else { 0.0 };
                    mot_errs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let p95_err = if !mot_errs.is_empty() { mot_errs[(mot_errs.len() * 95 / 100).min(mot_errs.len() - 1)] } else { 0.0 };
                    let max_err = mot_errs.last().copied().unwrap_or(0.0);
                    eprintln!(
                        "[LAT] pipe={pname} slots={n_slots} real={disp_real_fps} out={disp_out_fps} age={avg_age:.1}ms npu={avg_npu_w:.2}ms recv={avg_recv_w:.2}ms stage={avg_stage_w:.2}ms | mot_p95={p95_err:.2}ms mot_max={max_err:.2}ms rep={mot_repeats}/{scene_age_cnt} early={mot_early_clamps} evict={mot_evictions}"
                    );
                    lat_log_t = Instant::now();
                    scene_age_sum = 0.0; scene_age_cnt = 0;
                    npu_win_sum = 0.0; npu_win_cnt = 0;
                    recv_wait_sum = 0.0;
                    stage_wait_sum = 0.0; stage_wait_cnt = 0;
                    mot_errs.clear();
                    mot_repeats = 0;
                    mot_early_clamps = 0;
                    mot_evictions = 0;
                }
            } else {
                let rem = next_adaptive_tick.saturating_duration_since(now);
                let waiting_stage = pipeline_mode == 2 && (stage_pending[0] || stage_pending[1]) && !in_flight;
                let cap_sleep = if waiting_stage {
                    rem.saturating_sub(Duration::from_micros(300)).min(Duration::from_millis(2))
                } else if prediction_active {
                    // Capture sooner than the next planned Present so the worker starts earlier.
                    // Timer-based wait (not a busy spin); modest power tradeoff for fresher flow.
                    rem.saturating_sub(Duration::from_micros(300)).min(Duration::from_millis(3))
                } else if static_throttle {
                    // Keep DXGI capture & gamepad responsive (<=4ms) even while Present is throttled to 30Hz!
                    rem.saturating_sub(Duration::from_micros(300)).min(Duration::from_millis(4))
                } else {
                    rem.saturating_sub(Duration::from_micros(300))
                };
                if rem > Duration::from_micros(600) {
                    sleep_hr(cap_sleep, pipeline_mode >= 1 && in_flight);
                } else {
                    std::hint::spin_loop();
                }
            }
        } else if !acquired {
            sleep_hr(Duration::from_millis(2), pipeline_mode >= 1 && in_flight);
        }
    }

    if let Some(b)=comparison.take(){let _=finish_comparison(b,&mut split_mode,false,"app_exit");}
    menu_focus.end(hwnd);
    drop(tx_in);
    drop(rx_out);
    let _ = npu_thread.join();

    let total_s = t_start.elapsed().as_secs_f64();
    let avg_npu = if npu_runs > 0 { npu_ms_sum / npu_runs as f64 } else { 0.0 };
    let avg_gpu = if npu_runs > 0 { gpu_ms_sum / npu_runs as f64 } else { 0.0 };
    let mut ordered: Vec<f64> = npu_samples.into_iter().filter(|v| v.is_finite()).collect();
    ordered.sort_by(|a,b| a.total_cmp(b));
    let p95 = if ordered.is_empty() { 0.0 } else { ordered[((ordered.len()-1) as f64*0.95).ceil() as usize] };
    let source_age = if source_age_count == 0 { 0.0 } else { source_age_total/source_age_count as f64 };
    let json = format!(
        "{{\"ok\":true,\"duration_s\":{:.2},\"resolution\":[{},{}],\"real_captured_fps\":{:.1},\"output_submitted_fps\":{:.1},\"generated_submissions\":{},\"prediction_submitted\":{},\"prediction_no_pair\":{},\"prediction_stale_pair\":{},\"prediction_too_early\":{},\"prediction_too_late\":{},\"prediction_static_cut\":{},\"prediction_invalid_span\":{},\"present_errors\":{},\"avg_motion_worker_ms\":{:.2},\"p95_recent_motion_worker_ms\":{:.2},\"avg_gpu_cpu_submission_ms\":{:.2},\"avg_source_frame_age_ms\":{:.2}}}",
        total_s, width, height, real_frames as f64/total_s, out_frames as f64/total_s, generated_submitted, pred_total[0], pred_total[1], pred_total[2], pred_total[3], pred_total[4], pred_total[5], pred_total[6], present_errors, avg_npu, p95, avg_gpu, source_age
    );
    println!("RUST_NPU_STATS: {json}");
    let _ = std::fs::write(app_dir().join("last-session-stats.json"), &json);
    if !stats_out.is_empty() {
        let _ = std::fs::write(&stats_out, &json);
    }

    unsafe {
        for &(id, _, _) in &hotkeys {
            let _ = UnregisterHotKey(hwnd, id);
        }
        if let Some(h) = hi_timer { let _ = CloseHandle(h); }
        if let Some(ev) = npu_event { let _ = CloseHandle(ev); }
        remove_tray_icon(hwnd);
        let _ = DestroyWindow(hwnd);
        timeEndPeriod(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_profiles_handles_all_modes_and_ignores_legacy_sharp() {
        let ini = "
# comment
[GameA.exe]
mode_idx=6
cas_sharp=1
show_graph=0
show_fps=1
use_b1=1

[GameB.exe]
mode_idx=99
show_graph=1
show_fps=0
use_b1=0
";
        let p = parse_profiles_str(ini);
        assert_eq!(p.len(), 2);
        let a = p.get("gamea.exe").unwrap();
        assert_eq!(a.mode_idx, 6);
        assert!(!a.show_graph);
        assert_eq!(a.show_fps, 1);
        assert!(a.use_b1);

        let b = p.get("gameb.exe").unwrap();
        assert_eq!(b.mode_idx, 6); // clamped to 0..=6
        assert!(b.show_graph);
        assert_eq!(b.show_fps, 0);
        assert!(!b.use_b1);
    }

    #[test]
    fn mode_menu_order_covers_all_seven_modes_uniquely() {
        const ORDER: [i32; 7] = [0, 1, 5, 6, 2, 3, 4];
        let mut sorted = ORDER.to_vec();
        sorted.sort();
        assert_eq!(sorted, vec![0, 1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn vitis_ep_pkg_name_matches_winml_and_windowsworkload() {
        assert!(is_vitis_ep_pkg_name("Microsoft.WinML.AMD.NPU.EP.Framework.2_2.1000.81.0_x64__8wekyb3d8bbwe"));
        assert!(is_vitis_ep_pkg_name("WindowsWorkload.EP.AMD.VitisAI.Framework.1.8_1.8.80.0_x64__8wekyb3d8bbwe"));
        assert!(is_vitis_ep_pkg_name("WindowsWorkload.EP.AMD.VitisAI.1.8_1.8.58.0_x64__8wekyb3d8bbwe"));
        assert!(!is_vitis_ep_pkg_name("Microsoft.WindowsStore_22401.1401.0.0_x64__8wekyb3d8bbwe"));
    }
}


#[cfg(test)]
mod overlay_shader_tests {
    use super::*;
    #[test]
    fn shaders_compile_and_atlas_is_complete() {
        assert_eq!(include_bytes!("../assets/ui-font.r8").len(), 384*192);
        for entry in [s!("ps_copy"), s!("ps_warp"), s!("ps_refine_flow"), s!("ps_downscale")] {
            assert!(!compile_shader(entry, s!("ps_5_0")).is_empty());
        }
        assert!(!compile_shader(s!("vs_main"), s!("vs_5_0")).is_empty());
    }
}
