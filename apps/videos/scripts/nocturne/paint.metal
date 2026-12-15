#include <metal_stdlib>
using namespace metal;
using Image = texture2d<float>;
constexpr sampler sampleInk(filter::linear, mip_filter::linear, address::clamp_to_edge);
float ease(float start,float end,float frame) {
    float x=saturate((frame-start)/(end-start));
    return x*x*x*(10.+x*(-15.+6.*x));
}
float rounded(float2 p, float2 halfSize, float radius) {
    float2 q=abs(p)-halfSize+radius;
    return min(max(q.x,q.y),0.)+length(max(q,0.))-radius;
}
float3 caption(float3 color, Image words, float2 point, int row, float weight) {
    float2 uv=(point+float2(.791,.155-.025*(1.-weight)))/float2(.761,.338);
    if(any(uv<0.) || any(uv>1.)) return color;
    float alpha=words.sample(sampleInk,float2(uv.x,(uv.y+row)/10.),level(0.)).r;
    return mix(color,ink,alpha*weight);
}
float mask(Image words, float2 p, float2 center, float width, int row) {
    float2 uv = (p-center)/float2(width,width*640./1440.)+.5;
    if(any(uv<0.) || any(uv>1.)) return 0.;
    return words.sample(sampleInk,float2(uv.x,(row+uv.y)/10.),level(0.)).r;
}
float pulse(float time, float start, float end) {
    return ease(start-9.,start,time)-ease(end,end+12.,time);
}
float3 pointer(float3 page, Image arrow, float2 delta, float visibility, float press) {
    float r=length(delta);
    float rim=33.-5.*press;
    float edge=exp(-abs(r-rim)*.55);
    float specular=.36+.32*cos(2.*atan2(delta.y,delta.x)-1.);
    float3 light=float3(1.,.88,.62);
    float3 glass=mix(page,light,.115*exp(-r*r/2000.)+.055*(1.-smoothstep(rim-6.,rim,r)));
    glass+=specular*edge+.08*press*exp(-r*r/2800.);
    float2 uv=(delta/(2.1-.22*press)+5.)/float2(28.,40.);
    if(all(uv>=0.) && all(uv<=1.)) {
        float4 cursor=arrow.sample(sampleInk,uv,level(0.));
        glass=glass*(1.-cursor.a)+cursor.rgb;
    }
    return mix(page,glass,visibility);
}
float3 controls(float3 page, Image arrow, float2 coord, float2 recorded, float t, bool compare) {
    float2 point=coord*float2(1360,800);
    float first=compare ? 101. : 201.;
    float second=compare ? 197. : 297.;
    float hover=compare ? 444. : 394.;
    float2 target=float2(135.,356.);
    float emphasis=pulse(t,first-6.,first+20.);
    float visible=pulse(t,first,first+8.);
    float click=pulse(t,first,first+2.);
    float2 mouse=float2(115,356);
    if(t>first+34.) {
        target.y=309.;
        mouse.y=309.;
        emphasis=pulse(t,second-6.,second+23.);
        visible=pulse(t,second,second+8.);
        click=pulse(t,second,second+2.);
    }
    if(compare && t>=238.) {
        target.y=t<334.?356.:309.;
        emphasis=pulse(t,276.,304.)+pulse(t,351.,392.);
        click=pulse(t,286.,288.);
        visible=ease(251.,259.,t)-ease(313.,320.,t);
    }
    if(t>=hover-32.) {
        target.y=356.;
        mouse=float2(115,356);
        click=0.;
        emphasis=pulse(t,hover,compare?478.:528.);
        visible=compare ? ease(412.,422.,t)-ease(479.,491.,t) : pulse(t,394.,526.);
    }
    if(!compare && t>580.) {
        target=mouse=float2(299.,79.);
        visible=emphasis=pulse(t,626.,702.);
    }
    float2 d=(point-target)/float2(target.y==79.?55.:150.,34.);
    float glow=exp(-dot(d,d));
    page=page*(1.-.16*emphasis*(1.-glow)) + float3(.135,.105,.061)*glow*emphasis;
    if(compare && t>=238.) mouse=recorded;
    return pointer(page,arrow,point-mouse,visible,click);
}
kernel void expose(Image film [[texture(0)]],Image canvas [[texture(1)]],Image logo [[texture(2)]],Image words [[texture(3)]],
    Image before [[texture(4)]],Image after [[texture(5)]],Image arrow [[texture(6)]],constant float2 &mouse [[buffer(2)]],
    device uchar4 *out [[buffer(0)]],constant uint4 &s [[buffer(1)]],uint2 gid [[thread_position_in_grid]]) {
    bool compare = s.w == 1;
    float f=s.z;
    if(compare) {
        f=f<165. ? f : f<428. ? mix(165.,350.,(f-165.)/263.) : f<719. ? mix(350.,516.,(f-428.)/291.) : mix(516.,890.,(f-719.)/172.);
    }
    float2 p=(float2(gid)+.5-.5*float2(s.xy))/float(s.y);
    float account=ease(69.,176.,f);
    float close=ease(318.,412.,f);
    float open=compare ? ease(549.,814.,f) : ease(525.,627.,f);
    float finish=compare ? open : ease(717.,829.,f);
    float dusk=close-open;
    float2 uv=.5+p*float2(.474,.739)+float2(-.034+.069*account+.038*close-.1*finish,-.098+.045*dusk-.001*finish);
    uv+=float2(.014,-.012)*sin(.0035*f+uv.y*3.);
    float3 oil=canvas.sample(sampleInk,uv,level(.25)).rgb;
    float pigment=smoothstep(.19,.86,oil.r);
    float3 color=mix(oil,oil*float3(.858,.987,1.075)+float3(.071,.017,.032),account);
    color=mix(color,oil*float3(1.1,.83,.91)+float3(.03,.055,.055),dusk);
    color=mix(color,oil*float3(1.05,1.,.96),finish);
    color+=float3(.11,.084,.058)*pigment*exp(-4.*length(p+float2(.57,0.)));
    float travel=ease(66.,116.,f)-ease(116.,188.,f);
    float size=.544+.069*account+.515*close+.986*open-1.548*finish+.232*travel;
    float angle=-.305+.376*account-.272*close+.369*open-.168*finish;
    float tilt=.074-.108*account+.12*close-.126*open+.04*finish;
    float2 anchor=float2(-.17-.045*account+.021*close+.009*open-.019*finish-.516*travel,.014+.093*close+.784*open-.89*finish);
    float3 origin=float3(anchor,2.7);
    float3 right=float3(cos(angle),0.,sin(angle));
    float3 down=float3(-sin(tilt)*sin(angle),cos(tilt),sin(tilt)*cos(angle));
    float3 normal=cross(right,down);
    float3 ray=float3(p,2.7);
    float3 hit=ray*(dot(origin,normal)/dot(ray,normal))-origin;
    float2 local=float2(dot(hit,right),dot(hit,down))/size-float2(.85,0.);
    float time=s.z;
    float crop=compare ? ease(494.,555.,time)-ease(684.,749.,time) : 0.;
    float pair=compare ? ease(541.,574.,time)-ease(664.,697.,time) : 0.;
    float2 detail=float2(660.,270.)/1600.;
    float2 center=float2(1000.,801.)/1600.-float2(.85,.5);
    float2 rightCenter=float2(.415,-.027);
    float detailScale=.742/detail.x;
    float2 st=.5+local/float2(1.7,1.);
    float lod=max(0.,log2(1600./(float(s.y)*size)));
    float blur=4.3*dusk*smoothstep(.10,.32,.10-p.y)+3.85*dusk*smoothstep(.2,.44,abs(p.y-.09)) + 3.5*(open-finish)*smoothstep(.14,.41,abs(p.y-.03));
    float3 page;
    if(crop>0.) {
        local=mix(local,center+(p-rightCenter)/detailScale,crop);
        st=.5+local/float2(1.7,1.);
        page=after.sample(sampleInk,st,level((lod+blur)*(1.-crop))).rgb;
    } else {
        page=film.sample(sampleInk,st,level(lod+blur)).rgb;
        page=controls(page,arrow,st,mouse,time,compare);
    }
    float2 halfSize=mix(float2(.85,.5),detail*.5,crop);
    float2 offset=local-center*crop;
    float dist=rounded(offset,halfSize,corner);
    float shadow=rounded(offset-float2(.006,.021),halfSize,corner);
    color*=1.-.26*exp(-max(shadow,0.)*34.)-.09*exp(-max(dist,0.)*65.);
    float aa=1./(mix(size,detailScale,crop)*s.y);
    color=mix(color,page,1.-smoothstep(-aa,aa,dist));
    if(pair>0.) {
        float2 q=(p-float2(-.415,rightCenter.y+.04*(1.-pair)))/detailScale;
        float edge=rounded(q,detail*.5,corner);
        float shade=rounded(q-float2(.006,.021),detail*.5,corner);
        color*=1.-pair*(.26*exp(-max(shade,0.)*34.)+.09*exp(-max(edge,0.)*65.));
        color=mix(color,before.sample(sampleInk,.5+q/detail,level(0.)).rgb,pair*(1.-smoothstep(-aa,aa,edge)));
        color=mix(color,ink,pair*mask(words,p,float2(0.,-.306),.754,8));
        float2 label=float2(abs(p.x),p.y);
        color*=1.-.49*pair*exp(-pow((label.y-.278)*7.,2.));
        float alpha=mask(words,label,float2(.415,.289),.737,7);
        if(p.x<0.) alpha=mask(words,p,float2(-.415,.289),.737,6);
        color=mix(color,float3(1.),alpha*pair);
    }
    color=caption(color,words,p,0,1.-ease(62.,92.,f)+ease(771.,829.,f));
    if(compare) {
        color=caption(color,words,p,s.z<238 ? 4 : 5,ease(139.,168.,f)-ease(328.,354.,f));
        float key=pulse(time,352.,406.);
        float2 keyCenter=float2(-.533,.186);
        float keyText=mask(words,p,keyCenter,.487,9);
        float capsule=rounded(p-keyCenter,float2(.253,.050),.050);
        color=mix(color,ink,key*.89*(1.-smoothstep(-.001,.001,capsule)));
        color=mix(color,float3(1.),key*keyText);
    } else {
        color=caption(color,words,p,1,ease(160.,188.,f)-ease(318.,358.,f));
        color=caption(color,words,p,2,ease(358.,405.,f)-ease(519.,562.,f));
        color=caption(color,words,p,3,ease(565.,610.,f)-ease(707.,746.,f));
    }
    float2 markUV=(p+float2(.781,.277))/.099;
    if(all(markUV>0.) && all(markUV<1.)) {
        float4 mark=logo.sample(sampleInk,markUV,level(1.8));
        color=mix(color,mark.rgb,mark.a*(1.-ease(62.,92.,f)+ease(771.,829.,f)));
    }
    out[gid.y*s.x+gid.x]=uchar4(uchar3(saturate(color.bgr)*255.+.5),255);
}
