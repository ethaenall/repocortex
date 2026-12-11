export function run(test:(title:string, body:(t:{is(a:unknown,b:unknown):void;throws(fn:()=>unknown,pattern:RegExp):void})=>void)=>void, camelCase:(input:string)=>string):void;
