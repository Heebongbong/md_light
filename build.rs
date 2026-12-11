//! exe 파일 아이콘(탐색기·바로가기에 보이는 아이콘)을 Windows 리소스로 넣는다.
//! 실행 중 창 아이콘은 main.rs에서 따로 지정한다.

fn main() {
    embed_resource::compile("assets/md_light.rc", embed_resource::NONE).manifest_optional().unwrap();
}
