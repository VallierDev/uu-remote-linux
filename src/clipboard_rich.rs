//! Desktop clipboard format negotiation (text and PNG/DIB images). No file formats are offered.
use crate::clipboard::MAX_TEXT;
use crate::clipboard_protocol::{nested,varint};
use crate::protocol::{decode_wire,WireValue};
use std::collections::BTreeMap;
use std::sync::Arc;

const CF_DIB:u64=8;
const UNICODE_TEXT:u64=13;
const CF_DIBV5:u64=17;
/// The official Mac host offers its pasteboard text as format id 0 named `public.utf8-plain-text` (observed live).
const MAC_TEXT:&str="public.utf8-plain-text";
const MAC_PNG:&str="public.png";
const WIN_PNG:&str="PNG";
const MIME_PNG:&str="image/png";
const OFFER_PNG_ID:u64=0xC001;
const OFFER_MIME_PNG_ID:u64=0xC002;
const PNG_SIGNATURE:&[u8;8]=b"\x89PNG\r\n\x1a\n";

#[derive(Clone,PartialEq,Eq,Debug)]
pub enum ClipboardItem {
    Text(String),
    ImagePng(Vec<u8>),
}

#[derive(Clone,PartialEq,Eq,Debug)]
enum IncomingFormat {
    TextWindows,
    TextMac,
    ImagePng { id: u64, name: String },
    ImageDib { id: u64, name: &'static str },
}
impl IncomingFormat {
    fn id(&self)->u64{
        match self{
            Self::TextWindows=>UNICODE_TEXT,
            Self::TextMac=>0,
            Self::ImagePng{id,..}=>*id,
            Self::ImageDib{id,..}=>*id,
        }
    }
    fn name(&self)->&str{
        match self{
            Self::TextWindows=>"CF_UNICODETEXT",
            Self::TextMac=>MAC_TEXT,
            Self::ImagePng{name,..}=>name.as_str(),
            Self::ImageDib{name,..}=>name,
        }
    }
    fn is_image(&self)->bool{matches!(self,Self::ImagePng{..}|Self::ImageDib{..})}
    fn max_bytes(&self)->usize{if self.is_image(){MAX_IMAGE_WIRE}else{MAX_BYTES}}
    fn max_blocks(&self)->usize{if self.is_image(){MAX_IMAGE_BLOCKS}else{MAX_BYTES/BLOCK_BYTES+2}}
    fn decode(&self,data:Vec<u8>)->Result<ClipboardItem,&'static str>{
        match self{
            Self::TextWindows=>decode_windows(&data).map(ClipboardItem::Text),
            Self::TextMac=>{
                let slice=data.strip_suffix(&[0]).unwrap_or(&data);
                if slice.len()>MAX_TEXT{return Err("clipboard text exceeds limit");}
                let text=std::str::from_utf8(slice).map_err(|_|"invalid UTF-8 clipboard text")?;
                if text.contains('\0'){return Err("embedded NUL in clipboard text");}
                Ok(ClipboardItem::Text(text.to_owned()))
            }
            Self::ImagePng{..}=>{
                if data.len()>MAX_IMAGE_PNG||!data.starts_with(PNG_SIGNATURE){return Err("invalid clipboard PNG");}
                Ok(ClipboardItem::ImagePng(data))
            }
            Self::ImageDib{..}=>dib_to_png(&data).map(ClipboardItem::ImagePng),
        }
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum TextFormat {Windows,Mac}
impl TextFormat {
    fn id(self)->u64{match self{Self::Windows=>UNICODE_TEXT,Self::Mac=>0}}
    /// Issue #151 reports that Windows registers even `predefined_13` as a custom format.
    /// Omit the name for predefined id 13; verified with the official Windows viewer on an X11 host.
    fn offer_name(self)->Option<&'static str>{match self{Self::Windows=>None,Self::Mac=>Some(MAC_TEXT)}}
    fn encode(self,text:&str)->Vec<u8>{match self{Self::Windows=>encode_windows(text),Self::Mac=>text.as_bytes().to_vec()}}
}

fn classify_format(format:&[u8])->Option<IncomingFormat>{
    let id=number(format,1).ok()?;
    if id==UNICODE_TEXT{return Some(IncomingFormat::TextWindows);}
    let name=text_field(format,2).ok().filter(|s|!s.is_empty())
        .or_else(||text_field(format,3).ok().filter(|s|!s.is_empty()));
    if let Some(name)=name{
        if name==MAC_TEXT{return Some(IncomingFormat::TextMac);}
        if name.eq_ignore_ascii_case(MIME_PNG)||name.eq_ignore_ascii_case(WIN_PNG)||name==MAC_PNG{
            return Some(IncomingFormat::ImagePng{id,name:name.to_owned()});
        }
    }
    if id==CF_DIB{return Some(IncomingFormat::ImageDib{id:CF_DIB,name:"CF_DIB"});}
    if id==CF_DIBV5{return Some(IncomingFormat::ImageDib{id:CF_DIBV5,name:"CF_DIBV5"});}
    None
}

fn choose_format(offered:&[IncomingFormat],accept_images:bool)->Option<IncomingFormat>{
    if let Some(f)=offered.iter().find(|f|matches!(f,IncomingFormat::TextWindows)){return Some(f.clone());}
    if let Some(f)=offered.iter().find(|f|matches!(f,IncomingFormat::TextMac)){return Some(f.clone());}
    if !accept_images{return None;}
    if let Some(f)=offered.iter().find(|f|matches!(f,IncomingFormat::ImagePng{..})){return Some(f.clone());}
    if let Some(f)=offered.iter().find(|f|matches!(f,IncomingFormat::ImageDib{id:CF_DIB,..})){return Some(f.clone());}
    offered.iter().find(|f|matches!(f,IncomingFormat::ImageDib{..})).cloned()
}

pub const BLOCK_BYTES:usize=32*1024;
const MAX_RPC_BYTES:usize=262_144;
const MAX_BYTES:usize=MAX_TEXT*2+2;
pub const MAX_IMAGE_PNG:usize=16*1024*1024;
pub const MAX_IMAGE_WIRE:usize=32*1024*1024;
const MAX_IMAGE_BLOCKS:usize=4096;
const MAX_IMAGE_DIM:u32=16_384;
const MAX_IMAGE_PIXELS:u64=36_000_000;

pub struct ResultMessages {
    pub messages:Vec<(u32,Vec<u8>)>,
    pub text:Option<String>,
    pub image:Option<Vec<u8>>,
}
impl Default for ResultMessages {fn default()->Self{Self{messages:Vec::new(),text:None,image:None}}}

pub struct RawTransfer {
    format:IncomingFormat,
    data:Vec<u8>,
}
impl RawTransfer {
    pub fn is_heavy(&self)->bool{matches!(self.format,IncomingFormat::ImageDib{..})}
    pub fn decode(self)->Result<ClipboardItem,&'static str>{self.format.decode(self.data)}
}

pub enum ServedPayload {
    Shared(Arc<Vec<u8>>),
    Owned(Vec<u8>),
}
impl ServedPayload {
    pub fn as_slice(&self)->&[u8]{
        match self{
            Self::Shared(v)=>v.as_slice(),
            Self::Owned(v)=>v.as_slice(),
        }
    }
}

pub struct PendingServe {
    header:Vec<u8>,
    key:String,
    ask_id:u64,
    png:Arc<Vec<u8>>,
    to_dib:bool,
}
impl PendingServe {
    pub fn ask_id(&self)->u64{self.ask_id}
    pub fn is_heavy(&self)->bool{self.to_dib}
    pub fn encode_payload(&self)->Option<ServedPayload>{
        if self.to_dib{
            png_to_dib(&self.png).ok().map(ServedPayload::Owned)
        }else{
            Some(ServedPayload::Shared(Arc::clone(&self.png)))
        }
    }
    pub fn confirm_message(&self,block_count:Option<usize>)->(u32,Vec<u8>){
        let mut confirm=Vec::new();
        int(1,if block_count.is_some(){1}else{2},&mut confirm);
        string(2,&self.key,&mut confirm);
        if let Some(count)=block_count{int(3,count as u64,&mut confirm);}
        (22,response(&self.header,2,&confirm))
    }
    pub fn block_message(&self,id:u64,index_1based:usize,part:&[u8])->(u32,Vec<u8>){
        let mut block=Vec::new();
        string(1,&self.key,&mut block);
        int(2,index_1based as u64,&mut block);
        nested(3,part,&mut block);
        (21,request(id,3,&block))
    }
}

#[derive(Default)]
pub struct NonBlockingResult {
    pub messages:Vec<(u32,Vec<u8>)>,
    pub raw:Option<RawTransfer>,
    pub serve:Option<PendingServe>,
}

enum LocalItem {
    Text(String),
    ImagePng(Arc<Vec<u8>>),
}

struct Pending {key:String, format:IncomingFormat, count:Option<usize>, blocks:BTreeMap<usize,Vec<u8>>}
#[derive(Default)]
pub struct State {local:Option<LocalItem>, pending:Option<Pending>, accept_images:bool}
pub fn format_ids(rpc:&[u8])->Vec<u64>{
    let Ok(Some(clip))=bytes(rpc,9) else{return Vec::new();};
    let Ok(Some(list))=bytes(clip,1) else{return Vec::new();};
    let Ok(fields)=decode_wire(list) else{return Vec::new();};
    fields.iter().filter(|f|f.number==1).filter_map(|f|match f.value{WireValue::Bytes(format)=>number(format,1).ok(),_=>None}).take(32).collect()
}

/// Structure-only dump of a clipboard RPC for diagnostics (#211): field numbers, varint values
/// (ids, status codes, counts) and byte lengths, nested up to three levels. Never prints bytes,
/// so clipboard text cannot reach the log.
pub fn shape(data:&[u8])->String{
    fn walk(data:&[u8],depth:u8,out:&mut String){
        let Ok(fields)=decode_wire(data) else{out.push('?');return;};
        for (i,f) in fields.iter().take(16).enumerate(){
            if i>0{out.push(' ');}
            match f.value{
                WireValue::Varint(v)=>out.push_str(&format!("{}=v{}",f.number,v)),
                WireValue::Bytes(b)=>{
                    out.push_str(&format!("{}:{}b",f.number,b.len()));
                    if depth<3&&!b.is_empty()&&decode_wire(b).is_ok_and(|x|!x.is_empty()){out.push('{');walk(b,depth+1,out);out.push('}');}
                }
                _=>out.push_str(&format!("{}:other",f.number)),
            }
        }
        if fields.len()>16{out.push_str(" ...");}
    }
    let mut out=String::new();walk(data,0,&mut out);out
}

fn int(field:u32,value:u64,out:&mut Vec<u8>){varint(u64::from(field)<<3,out);varint(value,out);}
fn string(field:u32,value:&str,out:&mut Vec<u8>){nested(field,value.as_bytes(),out);}
fn number(data:&[u8],field:u32)->Result<u64,&'static str>{
    let fields=decode_wire(data).map_err(|_|"invalid clipboard message")?;
    match fields.iter().find(|f|f.number==field).map(|f|&f.value){
        Some(WireValue::Varint(v))=>Ok(*v),None=>Ok(0),_=>Err("invalid clipboard integer"),
    }
}
fn bytes(data:&[u8],field:u32)->Result<Option<&[u8]>,&'static str>{
    let fields=decode_wire(data).map_err(|_|"invalid clipboard message")?;
    match fields.iter().find(|f|f.number==field).map(|f|&f.value){
        Some(WireValue::Bytes(v))=>Ok(Some(*v)),None=>Ok(None),_=>Err("invalid clipboard bytes"),
    }
}
fn text_field(data:&[u8],field:u32)->Result<&str,&'static str>{
    std::str::from_utf8(bytes(data,field)?.unwrap_or(&[])).map_err(|_|"invalid clipboard string")
}
fn header(data:&[u8])->Result<&[u8],&'static str>{
    let h=bytes(data,1)?.ok_or("missing clipboard request header")?;
    if h.len()>32{return Err("clipboard header exceeds limit");}
    number(h,1)?;Ok(h)
}
fn request(id:u64,kind:u32,body:&[u8])->Vec<u8>{
    let mut h=Vec::new();int(1,id,&mut h);
    let mut clip=Vec::new();nested(kind,body,&mut clip);
    let mut rpc=Vec::new();nested(1,&h,&mut rpc);nested(9,&clip,&mut rpc);rpc
}
fn response(h:&[u8],kind:u32,body:&[u8])->Vec<u8>{
    let mut clip=Vec::new();nested(kind,body,&mut clip);
    let mut rpc=Vec::new();nested(1,h,&mut rpc);nested(5,&clip,&mut rpc);rpc
}
fn encode_windows(text:&str)->Vec<u8>{
    text.replace("\r\n","\n").replace('\n',"\r\n").encode_utf16().chain(std::iter::once(0)).flat_map(u16::to_le_bytes).collect()
}
fn decode_windows(data:&[u8])->Result<String,&'static str>{
    if data.len()>MAX_BYTES||data.len()%2!=0{return Err("invalid Unicode clipboard length");}
    let mut chars:Vec<u16>=data.chunks_exact(2).map(|v|u16::from_le_bytes([v[0],v[1]])).collect();
    if chars.last()==Some(&0){chars.pop();}
    if chars.contains(&0){return Err("embedded NUL in clipboard text");}
    let text=String::from_utf16(&chars).map_err(|_|"invalid Unicode clipboard text")?.replace("\r\n","\n");
    if text.len()>MAX_TEXT{return Err("clipboard text exceeds limit");}Ok(text)
}

fn le_u16(b:&[u8],off:usize)->u16{u16::from_le_bytes([b[off],b[off+1]])}
fn le_u32(b:&[u8],off:usize)->u32{u32::from_le_bytes([b[off],b[off+1],b[off+2],b[off+3]])}
fn le_i32(b:&[u8],off:usize)->i32{i32::from_le_bytes([b[off],b[off+1],b[off+2],b[off+3]])}

fn extract_mask(pixel:u32,mask:u32)->u8{
    if mask==0{return 0;}
    let shift=mask.trailing_zeros();
    let max=mask>>shift;
    let val=(pixel&mask)>>shift;
    ((u64::from(val)*255+(u64::from(max)/2))/u64::from(max)) as u8
}

/// Convert a Windows CF_DIB / CF_DIBV5 payload (BITMAPINFOHEADER..V5 + pixels) into PNG bytes.
pub(crate) fn dib_to_png(data:&[u8])->Result<Vec<u8>,&'static str>{
    dib_to_png_inner(data,None)
}

/// Convert a full BMP file (`BITMAPFILEHEADER` + DIB + pixels) into PNG bytes, honoring `bfOffBits`.
pub(crate) fn bmp_to_png(bmp:&[u8])->Result<Vec<u8>,&'static str>{
    if bmp.len()<54||bmp.len()>MAX_IMAGE_WIRE+14||&bmp[0..2]!=b"BM"{
        return Err("invalid BMP header");
    }
    let bf_off_bits=le_u32(bmp,10) as usize;
    if bf_off_bits<54||bf_off_bits>bmp.len(){
        return Err("invalid BMP pixel offset");
    }
    dib_to_png_inner(&bmp[14..],Some(bf_off_bits-14))
}

fn dib_to_png_inner(data:&[u8],pixel_offset_override:Option<usize>)->Result<Vec<u8>,&'static str>{
    if data.len()<40||data.len()>MAX_IMAGE_WIRE{return Err("invalid DIB size");}
    let bi_size=le_u32(data,0) as usize;
    if bi_size<40||bi_size>data.len(){return Err("invalid DIB header size");}
    let width_i=le_i32(data,4);
    let height_i=le_i32(data,8);
    if width_i<=0||height_i==0{return Err("invalid DIB dimensions");}
    let width=width_i as u32;
    let height=height_i.unsigned_abs();
    let top_down=height_i<0;
    if width>MAX_IMAGE_DIM||height>MAX_IMAGE_DIM||u64::from(width)*u64::from(height)>MAX_IMAGE_PIXELS{
        return Err("DIB dimensions exceed limit");
    }
    let bit_count=le_u16(data,14);
    if !matches!(bit_count,8|16|24|32){return Err("unsupported DIB bit depth");}
    let compression=le_u32(data,16);
    let clr_used=le_u32(data,32) as usize;
    if compression!=0&&compression!=3{return Err("unsupported DIB compression");}

    let mut pixel_offset=bi_size;
    let (r_mask,g_mask,b_mask,a_mask)=if compression==3{
        if bi_size==40{
            if data.len()<52{return Err("truncated DIB bitfields");}
            pixel_offset=52;
            (le_u32(data,40),le_u32(data,44),le_u32(data,48),0u32)
        }else if bi_size>=56{
            (le_u32(data,40),le_u32(data,44),le_u32(data,48),le_u32(data,52))
        }else if bi_size>=52{
            (le_u32(data,40),le_u32(data,44),le_u32(data,48),0u32)
        }else{
            return Err("invalid DIB bitfields header");
        }
    }else{(0,0,0,0)};

    let palette_offset=pixel_offset;
    let palette_entries=if bit_count<=8{
        if clr_used==0{1usize<<bit_count}else{clr_used}
    }else{
        clr_used
    };
    let max_palette_entries=(data.len().saturating_sub(palette_offset))/4;
    if palette_entries>max_palette_entries{return Err("invalid DIB palette");}
    let palette_bytes=palette_entries*4;
    pixel_offset=pixel_offset.checked_add(palette_bytes).ok_or("invalid DIB offset")?;
    if let Some(explicit_offset)=pixel_offset_override{
        if explicit_offset<pixel_offset||explicit_offset>data.len(){
            return Err("invalid BMP pixel offset");
        }
        pixel_offset=explicit_offset;
    }
    let stride=((usize::try_from(width).map_err(|_|"DIB overflow")?*usize::from(bit_count)+31)/32)*4;
    let pixel_bytes=stride.checked_mul(usize::try_from(height).map_err(|_|"DIB overflow")?).ok_or("DIB overflow")?;
    if pixel_offset.checked_add(pixel_bytes).is_none_or(|end|end>data.len()){
        return Err("truncated DIB pixel data");
    }
    let pixels=&data[pixel_offset..pixel_offset+pixel_bytes];
    let w=width as usize;
    let h=height as usize;

    let (color_type,encoded_pixels)=match bit_count{
        32=>{
            let mut rgba=vec![0u8;w*h*4];
            let mut has_alpha=false;
            for y in 0..h{
                let src_y=if top_down{y}else{h-1-y};
                let row=&pixels[src_y*stride..src_y*stride+w*4];
                let dst=&mut rgba[y*w*4..(y+1)*w*4];
                if compression==3{
                    for x in 0..w{
                        let p=le_u32(row,x*4);
                        let a=if a_mask!=0{extract_mask(p,a_mask)}else{0};
                        if a!=0{has_alpha=true;}
                        dst[x*4]=extract_mask(p,r_mask);
                        dst[x*4+1]=extract_mask(p,g_mask);
                        dst[x*4+2]=extract_mask(p,b_mask);
                        dst[x*4+3]=a;
                    }
                }else{
                    for x in 0..w{
                        let b=row[x*4];let g=row[x*4+1];let r=row[x*4+2];let a=row[x*4+3];
                        if a!=0{has_alpha=true;}
                        dst[x*4]=r;dst[x*4+1]=g;dst[x*4+2]=b;dst[x*4+3]=a;
                    }
                }
            }
            let explicit_alpha=compression==3&&a_mask!=0;
            if explicit_alpha||has_alpha{
                (png::ColorType::Rgba,rgba)
            }else{
                // Many Windows GDI 32-bit DIBs without an explicit alpha mask leave the alpha byte 0 on every pixel; treat as opaque RGB.
                let mut rgb=Vec::with_capacity(w*h*3);
                for px in rgba.chunks_exact(4){rgb.extend_from_slice(&px[..3]);}
                (png::ColorType::Rgb,rgb)
            }
        }
        24=>{
            let mut rgb=vec![0u8;w*h*3];
            for y in 0..h{
                let src_y=if top_down{y}else{h-1-y};
                let row=&pixels[src_y*stride..src_y*stride+w*3];
                let dst=&mut rgb[y*w*3..(y+1)*w*3];
                for x in 0..w{
                    dst[x*3]=row[x*3+2];
                    dst[x*3+1]=row[x*3+1];
                    dst[x*3+2]=row[x*3];
                }
            }
            (png::ColorType::Rgb,rgb)
        }
        16=>{
            let (rm,gm,bm,am)=if compression==3{(r_mask,g_mask,b_mask,a_mask)}else{(0x7C00,0x03E0,0x001F,0)};
            if am!=0{
                let mut rgba=vec![0u8;w*h*4];
                for y in 0..h{
                    let src_y=if top_down{y}else{h-1-y};
                    let row=&pixels[src_y*stride..src_y*stride+w*2];
                    let dst=&mut rgba[y*w*4..(y+1)*w*4];
                    for x in 0..w{
                        let p=u32::from(le_u16(row,x*2));
                        dst[x*4]=extract_mask(p,rm);
                        dst[x*4+1]=extract_mask(p,gm);
                        dst[x*4+2]=extract_mask(p,bm);
                        dst[x*4+3]=extract_mask(p,am);
                    }
                }
                (png::ColorType::Rgba,rgba)
            }else{
                let mut rgb=vec![0u8;w*h*3];
                for y in 0..h{
                    let src_y=if top_down{y}else{h-1-y};
                    let row=&pixels[src_y*stride..src_y*stride+w*2];
                    let dst=&mut rgb[y*w*3..(y+1)*w*3];
                    for x in 0..w{
                        let p=u32::from(le_u16(row,x*2));
                        dst[x*3]=extract_mask(p,rm);
                        dst[x*3+1]=extract_mask(p,gm);
                        dst[x*3+2]=extract_mask(p,bm);
                    }
                }
                (png::ColorType::Rgb,rgb)
            }
        }
        8=>{
            let palette=&data[palette_offset..palette_offset+palette_bytes];
            let mut rgb=vec![0u8;w*h*3];
            for y in 0..h{
                let src_y=if top_down{y}else{h-1-y};
                let row=&pixels[src_y*stride..src_y*stride+w];
                let dst=&mut rgb[y*w*3..(y+1)*w*3];
                for x in 0..w{
                    let idx=usize::from(row[x]);
                    if idx>=palette_entries{return Err("DIB palette index out of bounds");}
                    dst[x*3]=palette[idx*4+2];
                    dst[x*3+1]=palette[idx*4+1];
                    dst[x*3+2]=palette[idx*4];
                }
            }
            (png::ColorType::Rgb,rgb)
        }
        _=>return Err("unsupported DIB bit depth"),
    };

    let mut out=Vec::new();
    {
        let mut encoder=png::Encoder::new(&mut out,width,height);
        encoder.set_color(color_type);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer=encoder.write_header().map_err(|_|"PNG header encode failed")?;
        writer.write_image_data(&encoded_pixels).map_err(|_|"PNG data encode failed")?;
    }
    if out.len()>MAX_IMAGE_PNG{return Err("encoded PNG exceeds limit");}
    Ok(out)
}

/// Convert PNG bytes into a 24-bit bottom-up Windows CF_DIB (BITMAPINFOHEADER + BGR pixels).
pub(crate) fn png_to_dib(png_bytes:&[u8])->Result<Vec<u8>,&'static str>{
    if png_bytes.len()>MAX_IMAGE_PNG||!png_bytes.starts_with(PNG_SIGNATURE){return Err("invalid PNG");}
    let mut decoder=png::Decoder::new_with_limits(
        std::io::Cursor::new(png_bytes),
        png::Limits{bytes:128*1024*1024},
    );
    decoder.set_transformations(png::Transformations::EXPAND|png::Transformations::STRIP_16);
    let mut reader=decoder.read_info().map_err(|_|"PNG decode header failed")?;
    let info=reader.info();
    let width=info.width;
    let height=info.height;
    if width==0||height==0||width>MAX_IMAGE_DIM||height>MAX_IMAGE_DIM||u64::from(width)*u64::from(height)>MAX_IMAGE_PIXELS{
        return Err("PNG dimensions exceed limit");
    }
    let buf_size=reader.output_buffer_size().ok_or("PNG buffer size overflow")?;
    let mut buf=vec![0u8;buf_size];
    let frame=reader.next_frame(&mut buf).map_err(|_|"PNG decode frame failed")?;
    let raw=&buf[..frame.buffer_size()];
    let w=width as usize;
    let h=height as usize;
    let stride=(w*3+3)&!3;
    let image_size=stride.checked_mul(h).ok_or("DIB size overflow")?;
    let total=40usize.checked_add(image_size).ok_or("DIB size overflow")?;
    if total>MAX_IMAGE_WIRE{return Err("converted DIB exceeds limit");}

    let mut out=vec![0u8;total];
    out[0..4].copy_from_slice(&40u32.to_le_bytes());
    out[4..8].copy_from_slice(&(width as i32).to_le_bytes());
    out[8..12].copy_from_slice(&(height as i32).to_le_bytes());
    out[12..14].copy_from_slice(&1u16.to_le_bytes());
    out[14..16].copy_from_slice(&24u16.to_le_bytes());
    out[16..20].copy_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out[20..24].copy_from_slice(&(image_size as u32).to_le_bytes());

    let blend=|c:u8,a:u8|->u8{((u16::from(c)*u16::from(a)+255*(255-u16::from(a))+127)/255) as u8};
    let dst_pixels=&mut out[40..];
    for y in 0..h{
        let dst_row=&mut dst_pixels[(h-1-y)*stride..(h-1-y)*stride+w*3];
        match frame.color_type{
            png::ColorType::Rgb=>{
                let src=&raw[y*w*3..(y+1)*w*3];
                for x in 0..w{
                    dst_row[x*3]=src[x*3+2];
                    dst_row[x*3+1]=src[x*3+1];
                    dst_row[x*3+2]=src[x*3];
                }
            }
            png::ColorType::Rgba=>{
                let src=&raw[y*w*4..(y+1)*w*4];
                for x in 0..w{
                    let a=src[x*4+3];
                    dst_row[x*3]=blend(src[x*4+2],a);
                    dst_row[x*3+1]=blend(src[x*4+1],a);
                    dst_row[x*3+2]=blend(src[x*4],a);
                }
            }
            png::ColorType::Grayscale=>{
                let src=&raw[y*w..(y+1)*w];
                for x in 0..w{let v=src[x];dst_row[x*3]=v;dst_row[x*3+1]=v;dst_row[x*3+2]=v;}
            }
            png::ColorType::GrayscaleAlpha=>{
                let src=&raw[y*w*2..(y+1)*w*2];
                for x in 0..w{
                    let v=blend(src[x*2],src[x*2+1]);
                    dst_row[x*3]=v;dst_row[x*3+1]=v;dst_row[x*3+2]=v;
                }
            }
            _=>return Err("unsupported PNG color type"),
        }
    }
    Ok(out)
}

impl State{
    pub fn set_accept_images(&mut self,accept:bool){self.accept_images=accept;}
    pub fn offer(&mut self,id:u64,text:String)->Result<Vec<u8>,&'static str>{self.offer_formats(id,text,&[TextFormat::Windows])}
    /// Viewer offers: Windows hosts pick CF_UNICODETEXT, the official Mac host its UTF-8 type.
    pub fn offer_any_host(&mut self,id:u64,text:String)->Result<Vec<u8>,&'static str>{self.offer_formats(id,text,&[TextFormat::Windows,TextFormat::Mac])}
    fn offer_formats(&mut self,id:u64,text:String,formats:&[TextFormat])->Result<Vec<u8>,&'static str>{
        if text.len()>MAX_TEXT{return Err("clipboard text exceeds limit");}
        if text.contains('\0')||encode_windows(&text).len()>MAX_BYTES{return Err("clipboard encoded text exceeds limit");}
        self.local=Some(LocalItem::Text(text));
        let mut list=Vec::new();
        for kind in formats {let mut format=Vec::new();int(1,kind.id(),&mut format);if let Some(name)=kind.offer_name(){string(2,name,&mut format);}nested(1,&format,&mut list);}
        Ok(request(id,1,&list))
    }
    pub fn offer_image(&mut self,id:u64,png:Vec<u8>)->Result<Vec<u8>,&'static str>{
        if png.len()>MAX_IMAGE_PNG||!png.starts_with(PNG_SIGNATURE){return Err("invalid clipboard PNG");}
        self.local=Some(LocalItem::ImagePng(Arc::new(png)));
        let mut list=Vec::new();
        // Omit name for predefined CF_DIB (8), matching CF_UNICODETEXT (13).
        let mut dib=Vec::new();int(1,CF_DIB,&mut dib);nested(1,&dib,&mut list);
        for (fid,name) in [(OFFER_PNG_ID,WIN_PNG),(OFFER_MIME_PNG_ID,MIME_PNG)]{
            let mut fmt=Vec::new();int(1,fid,&mut fmt);string(2,name,&mut fmt);nested(1,&fmt,&mut list);
        }
        Ok(request(id,1,&list))
    }
    pub fn request_nonblocking(&mut self,rpc:&[u8],next:&mut impl FnMut()->u64)->Result<NonBlockingResult,&'static str>{
        if rpc.len()>MAX_RPC_BYTES{return Err("clipboard RPC exceeds limit");}
        let Some(clip)=bytes(rpc,9)? else{return Ok(NonBlockingResult::default());};
        let h=header(rpc)?;
        let mut out=NonBlockingResult::default();
        if let Some(list)=bytes(clip,1)?{
            out.messages.push((22,response(h,1,&[])));
            let fields=decode_wire(list).map_err(|_|"invalid clipboard format list")?;
            let offered:Vec<IncomingFormat>=fields.iter().filter(|f|f.number==1).filter_map(|f|match f.value{WireValue::Bytes(format)=>classify_format(format),_=>None}).collect();
            let chosen=choose_format(&offered,self.accept_images);
            self.pending=None;
            if chosen.is_none(){
                // Format ids/names only (never data), to learn non-Windows peers' formats.
                let formats:Vec<(u64,String)>=fields.iter().filter(|f|f.number==1).filter_map(|f|match f.value{WireValue::Bytes(format)=>Some(format),_=>None})
                    .take(8).map(|format|(number(format,1).unwrap_or(u64::MAX),decode_wire(format).ok().and_then(|x|x.into_iter().find_map(|y|match (y.number,y.value){(n,WireValue::Bytes(s)) if n!=1=>std::str::from_utf8(s).ok().map(|s|s.chars().take(48).collect()),_=>None})).unwrap_or_default())).collect();
                log::info!("Clipboard offer without a supported format: formats={formats:?}");
            }
            log::info!("Clipboard format list acked: chosen={}",chosen.as_ref().map_or("none",|f|f.name()));
            if let Some(format)=chosen{
                let id=next();
                let epoch=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as u32;
                let key=format!("{epoch:08x}-0000-4000-8000-{:012x}",id & 0xffffffffffff);
                let mut ask=Vec::new();int(1,format.id(),&mut ask);string(2,&key,&mut ask);string(3,format.name(),&mut ask);
                self.pending=Some(Pending{key,format,count:None,blocks:BTreeMap::new()});
                out.messages.push((21,request(id,2,&ask)));
            }
        }else if let Some(ask)=bytes(clip,2)?{
            let key=text_field(ask,2)?;
            if key.len()>256||key.is_empty(){return Err("invalid clipboard block key");}
            let ask_id=number(ask,1)?;
            let ask_name=text_field(ask,3).unwrap_or("");
            match self.local.as_ref(){
                Some(LocalItem::ImagePng(png))=>{
                    let wants_png=ask_id==OFFER_PNG_ID||ask_id==OFFER_MIME_PNG_ID||ask_name.eq_ignore_ascii_case(WIN_PNG)||ask_name.eq_ignore_ascii_case(MIME_PNG)||ask_name==MAC_PNG;
                    let wants_dib=!wants_png&&(ask_id==CF_DIB||ask_id==CF_DIBV5||ask_name=="CF_DIB"||ask_name=="CF_DIBV5");
                    if wants_png||wants_dib{
                        out.serve=Some(PendingServe{header:h.to_vec(),key:key.to_owned(),ask_id,png:Arc::clone(png),to_dib:wants_dib});
                        return Ok(out);
                    }
                    let mut confirm=Vec::new();int(1,2,&mut confirm);string(2,key,&mut confirm);
                    out.messages.push((22,response(h,2,&confirm)));
                    log::info!("Clipboard data request: format id={} bytes=0 blocks=0",ask_id);
                }
                other=>{
                    let data=match other{
                        Some(LocalItem::Text(text))=>{
                            if ask_id==UNICODE_TEXT{Some(TextFormat::Windows.encode(text))}
                            else if ask_name==MAC_TEXT{Some(TextFormat::Mac.encode(text))}
                            else{None}
                        }
                        _=>None,
                    };
                    let mut confirm=Vec::new();int(1,if data.is_some(){1}else{2},&mut confirm);string(2,key,&mut confirm);
                    if let Some(data)=&data{int(3,data.chunks(BLOCK_BYTES).len() as u64,&mut confirm);}
                    out.messages.push((22,response(h,2,&confirm)));
                    log::info!("Clipboard data request: format id={} bytes={} blocks={}",ask_id,data.as_ref().map_or(0,Vec::len),data.as_ref().map_or(0,|d|d.chunks(BLOCK_BYTES).len()));
                    if let Some(data)=data{
                        for (index,part) in data.chunks(BLOCK_BYTES).enumerate(){
                            let mut block=Vec::new();string(1,key,&mut block);int(2,(index+1) as u64,&mut block);nested(3,part,&mut block);
                            out.messages.push((21,request(next(),3,&block)));
                        }
                    }
                }
            }
        }else if let Some(block)=bytes(clip,3)?{
            let key=text_field(block,1)?;
            let index=usize::try_from(number(block,2)?).map_err(|_|"invalid clipboard block index")?;
            let data=bytes(block,3)?.unwrap_or(&[]);
            log::info!("Clipboard incoming block metadata: index={} bytes={}",index,data.len());
            let pending=self.pending.as_mut().ok_or("unsolicited clipboard block")?;
            let max_bytes=pending.format.max_bytes();
            let max_blocks=pending.format.max_blocks();
            if index>max_blocks||data.len()>max_bytes{return Err("clipboard block exceeds limit");}
            if key!=pending.key{return Err("unexpected clipboard block key");}
            if let Some(existing)=pending.blocks.get(&index){
                if existing!=data{return Err("conflicting clipboard block");}
            }else{
                if pending.blocks.values().map(Vec::len).sum::<usize>()+data.len()>max_bytes{return Err("clipboard transfer exceeds limit");}
                pending.blocks.insert(index,data.to_vec());
            }
            let mut confirm=Vec::new();string(1,key,&mut confirm);int(2,index as u64,&mut confirm);int(3,1,&mut confirm);
            out.messages.push((22,response(h,3,&confirm)));
            out.raw=self.complete_raw()?;
        }
        Ok(out)
    }
    pub fn request(&mut self,rpc:&[u8],next:&mut impl FnMut()->u64)->Result<ResultMessages,&'static str>{
        let step=self.request_nonblocking(rpc,next)?;
        let mut out=ResultMessages{messages:step.messages,text:None,image:None};
        if let Some(serve)=step.serve{
            let payload=serve.encode_payload();
            let slice=payload.as_ref().map(ServedPayload::as_slice);
            let block_count=slice.map(|d|d.chunks(BLOCK_BYTES).len());
            out.messages.push(serve.confirm_message(block_count));
            log::info!("Clipboard data request: format id={} bytes={} blocks={}",serve.ask_id(),slice.map_or(0,<[u8]>::len),block_count.unwrap_or(0));
            if let Some(data)=slice{
                for (index,part) in data.chunks(BLOCK_BYTES).enumerate(){
                    out.messages.push(serve.block_message(next(),index+1,part));
                }
            }
        }
        if let Some(raw)=step.raw{
            match raw.decode()?{
                ClipboardItem::Text(text)=>out.text=Some(text),
                ClipboardItem::ImagePng(png)=>out.image=Some(png),
            }
        }
        Ok(out)
    }
    pub fn response_nonblocking(&mut self,rpc:&[u8])->Result<Option<RawTransfer>,&'static str>{
        let Some(clip)=bytes(rpc,5)? else{return Ok(None);};
        let Some(confirm)=bytes(clip,2)? else{return Ok(None);};
        let Some(pending)=self.pending.as_mut() else{return Ok(None);};
        if text_field(confirm,2)?!=pending.key{return Ok(None);}
        let status=number(confirm,1)?;
        log::info!("Clipboard data confirmation metadata: status={} block_count={}",status,number(confirm,3)?);
        if status!=1{self.pending=None;return Ok(None);}
        let count=usize::try_from(number(confirm,3)?).map_err(|_|"invalid clipboard block count")?;
        let max_blocks=pending.format.max_blocks();
        if count==0||count>max_blocks{self.pending=None;return Err("invalid clipboard block count");}
        pending.count=Some(count);self.complete_raw()
    }
    pub fn response(&mut self,rpc:&[u8])->Result<Option<String>,&'static str>{
        match self.response_item(rpc)?{
            Some(ClipboardItem::Text(text))=>Ok(Some(text)),
            _=>Ok(None),
        }
    }
    pub fn response_item(&mut self,rpc:&[u8])->Result<Option<ClipboardItem>,&'static str>{
        match self.response_nonblocking(rpc)?{
            Some(raw)=>raw.decode().map(Some),
            None=>Ok(None),
        }
    }
    fn complete_raw(&mut self)->Result<Option<RawTransfer>,&'static str>{
        let Some(pending)=&self.pending else{return Ok(None);};
        let Some(count)=pending.count else{return Ok(None);};
        if pending.blocks.len()<count{return Ok(None);}
        // Native providers may number wire blocks from one while their internal
        // buffer slicing uses a zero-based index. Accept a complete contiguous
        // set in either convention; never complete from a missing middle block.
        let first=if (0..count).all(|i|pending.blocks.contains_key(&i)){0}
            else if (1..=count).all(|i|pending.blocks.contains_key(&i)){1}
            else{return Ok(None);};
        let data:Vec<u8>=(first..first+count).flat_map(|i|pending.blocks[&i].iter().copied()).collect();
        let format=pending.format.clone();self.pending=None;Ok(Some(RawTransfer{format,data}))
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    fn sample_png(w:u32,h:u32)->Vec<u8>{
        let mut out=Vec::new();
        let mut enc=png::Encoder::new(&mut out,w,h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer=enc.write_header().unwrap();
        let mut data=Vec::with_capacity((w*h*4) as usize);
        for y in 0..h{for x in 0..w{data.extend_from_slice(&[(x*37) as u8,(y*53) as u8,((x+y)*19) as u8,255]);}}
        writer.write_image_data(&data).unwrap();
        drop(writer);
        out
    }
    #[test]
    fn shape_reports_structure_without_bytes(){
        let mut confirm=Vec::new();int(1,2,&mut confirm);string(2,"secret-key",&mut confirm);
        let rpc=response(&[8,7],2,&confirm);
        let s=shape(&rpc);
        assert!(s.starts_with("1:2b{1=v7} 5:"),"{s}");
        assert!(s.contains("1=v2")&&!s.contains("secret"),"{s}");
    }
    #[test]
    fn windows_format_offer_omits_name_field_entirely(){
        for offer in [State::default().offer(42,"hi".into()).unwrap(),State::default().offer_any_host(42,"hi".into()).unwrap()]{
            assert_eq!(number(header(&offer).unwrap(),1),Ok(42));
            let list=bytes(bytes(&offer,9).unwrap().unwrap(),1).unwrap().unwrap();
            let formats=decode_wire(list).unwrap();
            let WireValue::Bytes(windows)=formats[0].value else{panic!("missing Windows format")};
            assert_eq!(windows,&[8,13]); // Only field 1: not even an empty field 2.
            assert!(decode_wire(windows).unwrap().iter().all(|field|field.number!=2));
            if formats.len()==2{
                let WireValue::Bytes(mac)=formats[1].value else{panic!("missing Mac format")};
                assert_eq!(number(mac,1),Ok(0));
                assert_eq!(bytes(mac,2),Ok(Some(MAC_TEXT.as_bytes())));
            }
        }
    }
    #[test]
    fn unnamed_windows_offer_still_serves_utf16le_with_crlf_and_nul(){
        let mut provider=State::default();
        provider.offer(1,"A中🙂\nB\r\n".into()).unwrap();
        let mut ask=Vec::new();int(1,13,&mut ask);string(2,"test-key",&mut ask);
        let out=provider.request(&request(2,2,&ask),&mut||3).unwrap();
        assert_eq!(out.messages.iter().map(|m|m.0).collect::<Vec<_>>(),vec![22,21]);
        let confirm=bytes(bytes(&out.messages[0].1,5).unwrap().unwrap(),2).unwrap().unwrap();
        assert_eq!(number(confirm,1),Ok(1));assert_eq!(number(confirm,3),Ok(1));
        let block=bytes(bytes(&out.messages[1].1,9).unwrap().unwrap(),3).unwrap().unwrap();
        assert_eq!(text_field(block,1),Ok("test-key"));
        assert_eq!(number(block,2),Ok(1));
        assert_eq!(bytes(block,3).unwrap().unwrap(),&[0x41,0,0x2d,0x4e,0x3d,0xd8,0x42,0xde,13,0,10,0,0x42,0,13,0,10,0,0,0]);
    }
    #[test] fn mac_utf8_text_round_trips_both_directions(){
        // Mac host offer: format list {1 id 0, 2 "public.utf8-plain-text"} (observed live).
        let mut mac=Vec::new();int(1,0,&mut mac);string(2,MAC_TEXT,&mut mac);
        let mut list=Vec::new();nested(1,&mac,&mut list);
        let mut viewer=State::default();let mut id=200;let mut next=||{id+=1;id};
        let asked=viewer.request(&request(7,1,&list),&mut next).unwrap();
        assert_eq!(asked.messages.len(),2);
        let ask_rpc=&asked.messages[1].1;let clip=bytes(ask_rpc,9).unwrap().unwrap();let ask=bytes(clip,2).unwrap().unwrap();
        assert_eq!(number(ask,1),Ok(0));assert_eq!(text_field(ask,3),Ok(MAC_TEXT));
        let key=text_field(ask,2).unwrap().to_owned();
        let mut confirm=Vec::new();int(1,1,&mut confirm);string(2,&key,&mut confirm);int(3,1,&mut confirm);
        assert_eq!(viewer.response(&response(header(ask_rpc).unwrap(),2,&confirm)).unwrap(),None);
        let mut block=Vec::new();string(1,&key,&mut block);int(2,0,&mut block);nested(3,"中文 text\n".as_bytes(),&mut block);
        assert_eq!(viewer.request(&request(8,3,&block),&mut next).unwrap().text.as_deref(),Some("中文 text\n"));
        // Viewer offer lists both formats; a Mac-style ask gets UTF-8 bytes back.
        let offer=viewer.offer_any_host(9,"hi".into()).unwrap();
        assert_eq!(format_ids(&offer),vec![13,0]);
        let mut ask=Vec::new();int(1,0,&mut ask);string(2,"k",&mut ask);string(3,MAC_TEXT,&mut ask);
        let out=viewer.request(&request(10,2,&ask),&mut next).unwrap();
        let data=bytes(bytes(bytes(&out.messages[1].1,9).unwrap().unwrap(),3).unwrap().unwrap(),3).unwrap().unwrap();
        assert_eq!(data,b"hi");
        // Host-side offers are unchanged: CF_UNICODETEXT only.
        let host_offer=State::default().offer(1,"hi".into()).unwrap();
        assert_eq!(format_ids(&host_offer),vec![13]);
        let list=bytes(bytes(&host_offer,9).unwrap().unwrap(),1).unwrap().unwrap();
        let format=bytes(list,1).unwrap().unwrap();
        assert_eq!(bytes(format,2),Ok(None));
    }
    #[test]
    fn desktop_clipboard_negotiates_and_buffers_unicode_until_confirmation(){
        let text="UU-test-中文🙂\n".repeat(900);
        let mut provider=State::default();let mut receiver=State::default();let mut id=10;let mut next=||{id+=1;id};
        let offer=provider.offer(1,text.clone()).unwrap();
        let result=receiver.request(&offer,&mut next).unwrap();assert_eq!(result.messages.len(),2);
        let send=provider.request(&result.messages[1].1,&mut next).unwrap();assert_eq!(send.messages.len(),2);
        // Blocks may arrive before DataConfirm; completion waits for both.
        for (_,block) in send.messages.iter().skip(1).rev(){assert!(receiver.request(block,&mut next).unwrap().text.is_none());}
        assert_eq!(receiver.response(&send.messages[0].1).unwrap(),Some(text));
    }
    #[test]
    fn rejects_invalid_unicode_unsolicited_blocks_and_unknown_formats(){
        assert!(decode_windows(&[0,0xd8,0,0]).is_err());
        assert!(decode_windows(&[1]).is_err());
        let mut s=State::default();let mut block=Vec::new();string(1,"unknown",&mut block);nested(3,&[0,0],&mut block);
        assert!(s.request(&request(1,3,&block),&mut||2).is_err());
        let mut format=Vec::new();int(1,15,&mut format);let mut list=Vec::new();nested(1,&format,&mut list);
        let out=s.request(&request(1,1,&list),&mut||2).unwrap();assert_eq!(out.messages.len(),1);assert!(s.pending.is_none());
    }
    #[test]
    fn accepts_one_based_wire_blocks_without_breaking_zero_based_provider(){
        let mut source=State::default();let mut target=State::default();let mut id=10;let mut next=||{id+=1;id};
        let offer=source.offer(1,"中文🙂".into()).unwrap();
        let offered=target.request(&offer,&mut next).unwrap();
        let sent=source.request(&offered.messages[1].1,&mut next).unwrap();
        assert!(target.response(&sent.messages[0].1).unwrap().is_none());
        let clip=bytes(&sent.messages[1].1,9).unwrap().unwrap();
        let original=bytes(clip,3).unwrap().unwrap();
        let mut block=Vec::new();string(1,text_field(original,1).unwrap(),&mut block);int(2,0,&mut block);nested(3,bytes(original,3).unwrap().unwrap(),&mut block);
        assert_eq!(target.request(&request(99,3,&block),&mut next).unwrap().text,Some("中文🙂".into()));
    }
    #[test]
    fn png_and_dib_roundtrip_and_multi_block_image_transfer(){
        let png=sample_png(160,120);
        let dib=png_to_dib(&png).unwrap();
        assert!(dib.len()>BLOCK_BYTES); // 160*120*3 + 40 = 57640 > 32768 -> multi-block
        let back_png=dib_to_png(&dib).unwrap();
        assert!(back_png.starts_with(PNG_SIGNATURE));
        // Host offers CF_DIB (unnamed) + PNG + image/png; receiver prefers PNG.
        let mut host=State::default();
        let mut peer=State::default();
        peer.set_accept_images(true);
        let mut id=50;let mut next=||{id+=1;id};
        let offer=host.offer_image(1,png.clone()).unwrap();
        assert_eq!(format_ids(&offer),vec![CF_DIB,OFFER_PNG_ID,OFFER_MIME_PNG_ID]);
        let offered=peer.request(&offer,&mut next).unwrap();
        assert_eq!(offered.messages.len(),2);
        let ask_rpc=&offered.messages[1].1;
        let ask=bytes(bytes(ask_rpc,9).unwrap().unwrap(),2).unwrap().unwrap();
        assert_eq!(number(ask,1),Ok(OFFER_PNG_ID));
        assert_eq!(text_field(ask,3),Ok(WIN_PNG));
        let sent=host.request(ask_rpc,&mut next).unwrap();
        assert!(peer.response_item(&sent.messages[0].1).unwrap().is_none());
        let mut got=None;
        for (_,blk) in sent.messages.iter().skip(1){
            let r=peer.request(blk,&mut next).unwrap();
            if r.image.is_some(){got=r.image;}
        }
        assert_eq!(got,Some(png.clone()));
        // Windows viewer asking specifically for CF_DIB (8) gets multi-block DIB back.
        let mut dib_ask=Vec::new();int(1,CF_DIB,&mut dib_ask);string(2,"dib-key",&mut dib_ask);
        let dib_sent=host.request(&request(99,2,&dib_ask),&mut next).unwrap();
        assert!(dib_sent.messages.len()>=3); // confirm + >=2 blocks
        let confirm=bytes(bytes(&dib_sent.messages[0].1,5).unwrap().unwrap(),2).unwrap().unwrap();
        assert_eq!(number(confirm,1),Ok(1));
        assert_eq!(number(confirm,3),Ok((dib_sent.messages.len()-1) as u64));
    }
    #[test]
    fn windows_dib_only_offer_converts_to_png_with_zero_alpha_handled(){
        // Construct a 2x2 32-bit BI_RGB bottom-up DIB with all alpha bytes = 0 (classic GDI screenshot).
        let mut dib=vec![0u8;40+2*2*4];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&2i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        // Bottom row (y=1): blue, green; top row (y=0): red, white; all alpha=0.
        dib[40..44].copy_from_slice(&[255,0,0,0]);
        dib[44..48].copy_from_slice(&[0,255,0,0]);
        dib[48..52].copy_from_slice(&[0,0,255,0]);
        dib[52..56].copy_from_slice(&[255,255,255,0]);
        let png=dib_to_png(&dib).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        assert_eq!(reader.info().color_type,png::ColorType::Rgb);
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[0..6],&[255,0,0,255,255,255]); // top row: red, white
        assert_eq!(&pixels[6..12],&[0,0,255,0,255,0]);   // bottom row: blue, green
        // Offer CF_DIB (8) only and verify receiver asks for id 8 and outputs PNG.
        let mut fmt=Vec::new();int(1,CF_DIB,&mut fmt);
        let mut list=Vec::new();nested(1,&fmt,&mut list);
        let mut receiver=State::default();
        receiver.set_accept_images(true);
        let mut id=1;let mut next=||{id+=1;id};
        let offered=receiver.request(&request(1,1,&list),&mut next).unwrap();
        let ask_rpc=&offered.messages[1].1;
        let ask=bytes(bytes(ask_rpc,9).unwrap().unwrap(),2).unwrap().unwrap();
        assert_eq!(number(ask,1),Ok(CF_DIB));
        let key=text_field(ask,2).unwrap().to_owned();
        let mut confirm=Vec::new();int(1,1,&mut confirm);string(2,&key,&mut confirm);int(3,1,&mut confirm);
        assert!(receiver.response_item(&response(header(ask_rpc).unwrap(),2,&confirm)).unwrap().is_none());
        let mut blk=Vec::new();string(1,&key,&mut blk);int(2,1,&mut blk);nested(3,&dib,&mut blk);
        let got=receiver.request(&request(2,3,&blk),&mut next).unwrap();
        assert!(got.image.as_deref().is_some_and(|b|b.starts_with(PNG_SIGNATURE)));
    }
    #[test]
    fn default_state_ignores_image_only_offers_without_data_request(){
        let mut host=State::default();
        let offer=host.offer_image(1,sample_png(8,8)).unwrap();
        let mut text_only_peer=State::default();
        let mut id=10;let mut next=||{id+=1;id};
        let out=text_only_peer.request(&offer,&mut next).unwrap();
        assert_eq!(out.messages.len(),1); // FormatList ack only, no DataRequest
        assert_eq!(out.messages[0].0,22);
        assert!(text_only_peer.pending.is_none());
    }
    #[test]
    fn dibv5_explicit_alpha_mask_preserves_fully_transparent_pixels(){
        // 1x1 32-bit BI_BITFIELDS DIBV5 (bi_size=124) with explicit a_mask=0xff000000 and pixel alpha=0.
        let mut dib=vec![0u8;124+4];
        dib[0..4].copy_from_slice(&124u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[16..20].copy_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        dib[40..44].copy_from_slice(&0x00ff_0000u32.to_le_bytes()); // r_mask
        dib[44..48].copy_from_slice(&0x0000_ff00u32.to_le_bytes()); // g_mask
        dib[48..52].copy_from_slice(&0x0000_00ffu32.to_le_bytes()); // b_mask
        dib[52..56].copy_from_slice(&0xff00_0000u32.to_le_bytes()); // a_mask
        // Transparent red pixel: R=255, G=0, B=0, A=0 -> 0x00ff0000
        dib[124..128].copy_from_slice(&0x00ff_0000u32.to_le_bytes());
        let png=dib_to_png(&dib).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        assert_eq!(reader.info().color_type,png::ColorType::Rgba);
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[..4],&[255,0,0,0]);
    }
    #[test]
    fn dibv5_16bit_explicit_alpha_mask_preserves_rgba(){
        // 1x1 16-bit BI_BITFIELDS DIBV5 (ARGB1555) with a_mask=0x8000 and transparent red pixel 0x7c00.
        let mut dib=vec![0u8;124+4];
        dib[0..4].copy_from_slice(&124u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&16u16.to_le_bytes());
        dib[16..20].copy_from_slice(&3u32.to_le_bytes()); // BI_BITFIELDS
        dib[40..44].copy_from_slice(&0x7c00u32.to_le_bytes()); // r_mask
        dib[44..48].copy_from_slice(&0x03e0u32.to_le_bytes()); // g_mask
        dib[48..52].copy_from_slice(&0x001fu32.to_le_bytes()); // b_mask
        dib[52..56].copy_from_slice(&0x8000u32.to_le_bytes()); // a_mask
        dib[124..126].copy_from_slice(&0x7c00u16.to_le_bytes()); // transparent red
        let png=dib_to_png(&dib).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        assert_eq!(reader.info().color_type,png::ColorType::Rgba);
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[..4],&[255,0,0,0]);

        // Same header with opaque green pixel (0x83e0) -> [0, 255, 0, 255].
        dib[124..126].copy_from_slice(&0x83e0u16.to_le_bytes());
        let png=dib_to_png(&dib).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        assert_eq!(reader.info().color_type,png::ColorType::Rgba);
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[..4],&[0,255,0,255]);
    }
    #[test]
    fn dibv5_extended_header_skips_clr_used_palette_and_rejects_overflow(){
        // 1x1 24-bit DIBV5 (bi_size=124) with clr_used=1 (4-byte palette entry) before pixel data.
        let mut dib=vec![0u8;124+4+4];
        dib[0..4].copy_from_slice(&124u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&24u16.to_le_bytes());
        dib[32..36].copy_from_slice(&1u32.to_le_bytes()); // clr_used = 1
        dib[124..128].copy_from_slice(&[255,0,0,0]); // palette entry (blue)
        dib[128..132].copy_from_slice(&[0,0,255,0]); // actual pixel (BGR = red)
        let png=dib_to_png(&dib).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[..3],&[255,0,0]);

        // Huge clr_used must be rejected cleanly without overflow.
        let mut bad=dib.clone();
        bad[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(dib_to_png(&bad),Err("invalid DIB palette"));

        // Unsupported bit depth rejected before palette/stride calculation.
        let mut bad_bpp=dib;
        bad_bpp[14..16].copy_from_slice(&4u16.to_le_bytes());
        assert_eq!(dib_to_png(&bad_bpp),Err("unsupported DIB bit depth"));
    }
    #[test]
    fn bmp_to_png_honors_bf_off_bits_gap_and_rejects_invalid_offsets(){
        // 1x1 24-bit BMP with 14-byte file header + 40-byte DIB header + 4-byte gap (bfOffBits=58) + red pixel.
        let mut bmp=vec![0u8;14+40+4+4];
        let bmp_len=bmp.len() as u32;
        bmp[0..2].copy_from_slice(b"BM");
        bmp[2..6].copy_from_slice(&bmp_len.to_le_bytes());
        bmp[10..14].copy_from_slice(&58u32.to_le_bytes()); // bfOffBits
        bmp[14..18].copy_from_slice(&40u32.to_le_bytes()); // biSize
        bmp[18..22].copy_from_slice(&1i32.to_le_bytes());  // width
        bmp[22..26].copy_from_slice(&1i32.to_le_bytes());  // height
        bmp[26..28].copy_from_slice(&1u16.to_le_bytes());  // planes
        bmp[28..30].copy_from_slice(&24u16.to_le_bytes()); // bitCount
        bmp[54..58].copy_from_slice(&[0,0,0,0]);           // 4-byte gap
        bmp[58..62].copy_from_slice(&[0,0,255,0]);         // BGR red pixel + padding
        let png=bmp_to_png(&bmp).unwrap();
        let dec=png::Decoder::new(std::io::Cursor::new(&png));
        let mut reader=dec.read_info().unwrap();
        let mut pixels=vec![0u8;reader.output_buffer_size().unwrap()];
        reader.next_frame(&mut pixels).unwrap();
        assert_eq!(&pixels[..3],&[255,0,0]);

        // bfOffBits pointing inside header must be rejected.
        let mut inside=bmp.clone();
        inside[10..14].copy_from_slice(&40u32.to_le_bytes());
        assert_eq!(bmp_to_png(&inside),Err("invalid BMP pixel offset"));

        // bfOffBits beyond EOF must be rejected.
        let mut past_eof=bmp;
        past_eof[10..14].copy_from_slice(&100u32.to_le_bytes());
        assert_eq!(bmp_to_png(&past_eof),Err("invalid BMP pixel offset"));
    }
}
