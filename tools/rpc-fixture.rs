use std::io::{self,BufRead,Write};
use std::path::PathBuf;
fn main(){
 // 托管 CLI 以 CODEX_HOME 隔离并清空环境：优先读该目录内的夹具配置，未设置时保留旧环境变量回退。
 let home=std::env::var_os("CODEX_HOME").map(PathBuf::from);
 let mode=home.as_ref().and_then(|h|std::fs::read_to_string(h.join("fixture-mode.txt")).ok()).map(|s|s.trim().to_string()).filter(|s|!s.is_empty()).unwrap_or_else(||std::env::var("TASKBAR_FIXTURE_CASE").unwrap_or_default());
 let log=home.as_ref().map(|h|h.join("rpc.log")).or_else(||std::env::var("TASKBAR_FIXTURE_LOG").ok().map(PathBuf::from));
 for line in io::stdin().lock().lines(){
  let Ok(line)=line else{break};
  let id=line.split("\"id\":").nth(1).and_then(|s|s.split(|c:char|!c.is_ascii_digit()).next()).and_then(|s|s.parse::<u64>().ok());
  let Some(id)=id else{continue};
  if line.contains("initialize"){println!("{{\"id\":{id},\"result\":{{}}}}");}
  if let Some(path)=&log{use std::fs::OpenOptions;if let Ok(mut f)=OpenOptions::new().create(true).append(true).open(path){let _=writeln!(f,"{}",if line.contains("rateLimits/read"){"quota"}else{"other"});}}
  if line.contains("account/read"){
   if mode=="crash"{std::process::exit(2);}
   if mode=="timeout"{continue;}
   if mode=="unauth"{println!("{{\"id\":{id},\"result\":{{\"account\":null,\"requiresOpenaiAuth\":true}}}}");}
   else{println!("{{\"id\":{id},\"result\":{{\"account\":{{\"type\":\"chatgpt\",\"email\":\"fixture@example.test\"}}}}}}");}
  }else if line.contains("rateLimits/read"){
   let recovering = mode=="recover" && std::env::var("TASKBAR_FIXTURE_RECOVERY_FILE").is_ok_and(|path|std::fs::OpenOptions::new().write(true).create_new(true).open(path).is_ok());
   if mode=="error"{println!("{{\"id\":{id},\"error\":{{\"message\":\"SECRET_TOKEN\"}}}}");}
   else if matches!(mode.as_str(),"401"|"403"|"429"|"proxy"|"network") || recovering {
    let message=match mode.as_str(){"401"=>"HTTP 401 SECRET_TOKEN", "403"=>"HTTP 403 SECRET_TOKEN", "429"=>"HTTP 429 SECRET_TOKEN", "proxy"=>"proxy connect failed user:SECRET_TOKEN", _=>"error sending request SECRET_TOKEN"};
    let delay=if mode=="429"{120}else{0};
    println!("{{\"id\":{id},\"error\":{{\"code\":-32000,\"message\":\"{message}\",\"data\":{{\"retryAfterSeconds\":{delay}}}}}}}");
   }
   else if mode=="format"{println!("{{\"id\":{id},\"result\":{{\"unexpected\":\"SECRET_TOKEN\"}}}}");}
   else{
    if mode=="noise"{println!("garbage\n{{\"id\":9999,\"result\":{{}}}}\n{{\"method\":\"account/rateLimits/updated\",\"params\":{{}}}}");}
    println!("{{\"id\":{id},\"result\":{{\"rateLimits\":{{\"primary\":{{\"usedPercent\":27,\"windowDurationMins\":300}},\"secondary\":{{\"usedPercent\":39,\"windowDurationMins\":10080}}}},\"rateLimitResetCredits\":{{\"availableCount\":2,\"credits\":null}}}}}}");
   }
  }
  io::stdout().flush().unwrap();
 }
}
