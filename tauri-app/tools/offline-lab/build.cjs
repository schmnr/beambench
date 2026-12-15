const fs=require('node:fs');
const {buildSync}=require('esbuild');
process.chdir(__dirname);
fs.mkdirSync('dist',{recursive:true});
for(const [src,target] of [['labapp','labapp.js'],['labcli','regression.cjs'],['labmain','simulator.cjs']]){
  buildSync({absWorkingDir:__dirname,entryPoints:[src+'.ts'],outfile:'dist/'+target,bundle:true,
    platform:src==='labapp'?'browser':'node',minify:src==='labapp'});
}
const template=fs.readFileSync('labhtml.html','utf8');
fs.writeFileSync('dist/BeamBench-Offline-Lab.html',template.replace('APP_JS',()=>fs.readFileSync('dist/labapp.js','utf8')));
