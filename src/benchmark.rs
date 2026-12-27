//! Local-only 60s comparison. Captured frames and submissions are not scan-out FPS.
use std::{path::{Path,PathBuf},time::{Instant,SystemTime,UNIX_EPOCH}};

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Phase { BalancedWarmup=1, Balanced=2, PredictWarmup=3, Predict=4, Finished=5 }
impl Phase {
    pub fn at(seconds:f64)->Self {
        if seconds<5.0 {Self::BalancedWarmup}
        else if seconds<30.0 {Self::Balanced}
        else if seconds<35.0 {Self::PredictWarmup}
        else if seconds<60.0 {Self::Predict}
        else {Self::Finished}
    }
    fn sample_index(self)->Option<usize> {
        match self {Self::Balanced=>Some(0),Self::Predict=>Some(1),_=>None}
    }
    pub fn predictive(self)->bool { matches!(self,Self::PredictWarmup|Self::Predict) }
}
#[derive(Clone,Copy)]
pub struct Settings {
    pub predictive:bool, pub adaptive:bool, pub block1:bool, pub split:bool,
    pub mode:i32, pub pipeline:u8, pub two_slots:bool,
}
#[derive(Default)]
pub struct Samples {
    captured:u64, submitted:u64, generated:u64, prediction:[u64;7],
    raw_submitted:u64, raw_repeated:u64, present_errors:u64,
    worker:Vec<f64>, flow_ready_age:Vec<f64>, source_age:Vec<f64>, gaps:Vec<f64>,
    last_raw:Option<u64>, last_present:Option<Instant>,
}
fn sample(values:&mut Vec<f64>,value:f64) {
    if value.is_finite() && value>=0.0 && values.len()<16_384 {values.push(value);}
}
fn percentile(values:&[f64],p:f64)->String {
    if values.is_empty() {return "null".into();}
    let mut ordered=values.to_vec();ordered.sort_by(f64::total_cmp);
    let index=((ordered.len()-1) as f64*p).ceil() as usize;
    format!("{:.3}",ordered[index])
}
fn quote(s:&str)->String {
    let mut output=String::from("\"");
    for c in s.chars() {
        match c {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            c if c.is_control()=>output.push_str(&format!("\\u{:04x}",c as u32)),
            c=>output.push(c),
        }
    }
    output.push('"');output
}
impl Samples {
    fn prepared()->Self {
        Self {worker:Vec::with_capacity(4096),flow_ready_age:Vec::with_capacity(4096),
            source_age:Vec::with_capacity(4096),gaps:Vec::with_capacity(4096),..Self::default()}
    }
    fn json(&self,seconds:f64)->String {
        let fps=|n:u64| if seconds>0.0 {format!("{:.2}",n as f64/seconds)}else{"null".into()};
        format!(concat!(
          "{{\"measured_seconds\":{:.2},\"captured_frames\":{},\"captured_fps\":{},",
          "\"successful_submissions\":{},\"submitted_fps\":{},\"generated_submissions\":{},\"generated_fps\":{},",
          "\"raw_submissions\":{},\"repeated_raw_submissions\":{},\"present_errors\":{},",
          "\"predicted_submissions\":{},\"prediction_no_pair\":{},\"prediction_stale_pair\":{},",
          "\"prediction_too_early\":{},\"prediction_too_late\":{},\"prediction_static_or_cut\":{},\"prediction_invalid_span\":{},",
          "\"motion_worker_samples\":{},\"motion_worker_ms_p50\":{},\"motion_worker_ms_p95\":{},",
          "\"flow_cpu_ready_age_ms_p50\":{},\"flow_cpu_ready_age_ms_p95\":{},",
          "\"source_frame_age_ms_p50\":{},\"source_frame_age_ms_p95\":{},",
          "\"submission_gap_ms_p50\":{},\"submission_gap_ms_p95\":{},\"submission_gap_ms_p99\":{}}}"),
          seconds,self.captured,fps(self.captured),self.submitted,fps(self.submitted),self.generated,fps(self.generated),
          self.raw_submitted,self.raw_repeated,self.present_errors,self.prediction[0],self.prediction[1],self.prediction[2],
          self.prediction[3],self.prediction[4],self.prediction[5],self.prediction[6],
          self.worker.len(),percentile(&self.worker,0.50),percentile(&self.worker,0.95),
          percentile(&self.flow_ready_age,0.50),percentile(&self.flow_ready_age,0.95),
          percentile(&self.source_age,0.50),percentile(&self.source_age,0.95),
          percentile(&self.gaps,0.50),percentile(&self.gaps,0.95),percentile(&self.gaps,0.99))
    }
}

pub struct Benchmark {
    started:Instant,
    unix_started:u64,
    pub phase:Phase,
    pub original:Settings,
    resolution:[u32;2],
    game:Option<String>,
    stats:[Samples;2],
}
impl Benchmark {
    pub fn new(settings:Settings,resolution:[u32;2],game:Option<String>)->Self {
        Self {started:Instant::now(),unix_started:SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs(),
            phase:Phase::BalancedWarmup, original:settings,resolution,game,stats:std::array::from_fn(|_|Samples::prepared())}
    }
    pub fn tick(&mut self)->bool {
        let phase=Phase::at(self.started.elapsed().as_secs_f64());
        if phase==self.phase {false}else{self.phase=phase;true}
    }
    pub fn remaining(&self)->i32 {
        (60.0-self.started.elapsed().as_secs_f64()).ceil().clamp(0.0,60.0) as i32
    }
    fn measured(&mut self)->Option<&mut Samples> {
        self.phase.sample_index().map(|i|&mut self.stats[i])
    }
    pub fn capture(&mut self) {if let Some(s)=self.measured(){s.captured+=1;}}
    pub fn motion(&mut self,worker_ms:f64,flow_ready_ms:f64) {
        if let Some(s)=self.measured(){sample(&mut s.worker,worker_ms); sample(&mut s.flow_ready_age,flow_ready_ms);}
    }
    pub fn present(&mut self,mode:i32,pred_reason:Option<usize>,raw_id:u64,age_ms:f64,at:Instant) {
        if let Some(s)=self.measured() {
            s.submitted+=1;
            if mode==0||mode==3 {s.generated+=1;} else {
                s.raw_submitted+=1;
                if s.last_raw==Some(raw_id){s.raw_repeated+=1;}
                s.last_raw=Some(raw_id);
            }
            if let Some(reason)=pred_reason {if reason<7{s.prediction[reason]+=1;}}
            sample(&mut s.source_age,age_ms);
            if let Some(last)=s.last_present {sample(&mut s.gaps,at.saturating_duration_since(last).as_secs_f64()*1000.0);}
            s.last_present=Some(at);
        }
    }
    pub fn present_error(&mut self){if let Some(s)=self.measured(){s.present_errors+=1;}}
    pub fn report(&self,dir:&Path,completed:bool,reason:&str)->std::io::Result<PathBuf> {
        let elapsed=self.started.elapsed().as_secs_f64();
        let measured_secs=[(elapsed-5.0).clamp(0.0,25.0),(elapsed-35.0).clamp(0.0,25.0)];
        let factor=match self.original.mode {0=>"2x",1=>"3x",5=>"4x",2=>"adaptive72",3=>"adaptive90",4=>"adaptive120",6=>"adaptive60",_=>"unknown"};
        let game=self.game.as_deref().map(quote).unwrap_or_else(||"null".into());
        let json=format!(concat!(
            "{{\"schema\":1,\"app_version\":{},\"started_unix\":{},\"completed\":{},\"end_reason\":{},",
            "\"resolution\":[{},{}],\"game_exe_name\":{},\"multiplier\":{},\"pipeline\":{},\"two_slots\":{},",
            "\"fixed_block1\":{},\"warmup_seconds_per_mode\":5,\"target_measure_seconds_per_mode\":25,",
            "\"tdp_watts\":null,\"measurements_note\":\"Submission gaps and source age are CPU-side proxies; not display FPS, input-to-photon latency, NPU utilization or power.\",",
            "\"balanced\":{},\"predictive\":{}}}\n"),
            quote(env!("CARGO_PKG_VERSION")),self.unix_started,completed,quote(reason),self.resolution[0],self.resolution[1],
            game,quote(factor),self.original.pipeline,self.original.two_slots,self.original.block1,
            self.stats[0].json(measured_secs[0]),self.stats[1].json(measured_secs[1]));
        std::fs::create_dir_all(dir)?;
        let timestamped=dir.join(format!("comparison-{}.json",self.unix_started));
        std::fs::write(&timestamped,&json)?;
        std::fs::write(dir.join("benchmark-latest.json"),json)?;
        Ok(timestamped)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn phases_are_equal_and_warmups_excluded() {
        assert_eq!(Phase::at(0.0),Phase::BalancedWarmup);
        assert_eq!(Phase::at(5.0),Phase::Balanced);
        assert_eq!(Phase::at(30.0),Phase::PredictWarmup);
        assert_eq!(Phase::at(35.0),Phase::Predict);
        assert_eq!(Phase::at(60.0),Phase::Finished);
        assert_eq!(Phase::BalancedWarmup.sample_index(),None);
        assert_eq!(Phase::PredictWarmup.sample_index(),None);
        assert!(!Phase::Balanced.predictive());assert!(Phase::Predict.predictive());
    }
    #[test] fn metrics_split_and_repeats_are_counted() {
        let settings=Settings{predictive:false,adaptive:false,block1:false,split:false,mode:1,pipeline:2,two_slots:true};
        let mut b=Benchmark::new(settings,[1920,1080],None);
        b.capture();assert_eq!(b.stats[0].captured,0);
        b.phase=Phase::Balanced;b.capture();
        let now=Instant::now();
        b.present(1,None,8,4.0,now);
        b.present(1,None,8,5.0,now+std::time::Duration::from_millis(10));
        b.phase=Phase::Predict;b.present(3,Some(0),8,6.0,now);
        b.present(1,Some(4),9,2.0,now);
        assert_eq!(b.stats[0].captured,1);assert_eq!(b.stats[0].raw_repeated,1);
        assert_eq!(b.stats[0].gaps.len(),1);assert_eq!(b.stats[1].generated,1);
        assert_eq!(b.stats[1].prediction[0],1);assert_eq!(b.stats[1].prediction[4],1);
        assert_eq!(percentile(&[],0.95),"null");
        assert_eq!(quote("a\"b\\c"),"\"a\\\"b\\\\c\"");
    }
}
