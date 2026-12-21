pub fn flow<'a,V>(mut text:impl FnMut(u32)->&'a str,mut view:impl FnMut(u32)->V)->unuit_field::flow_tree::Node<'a,V>{
use unuit_field::flow_tree::Node;
let _=(&mut text,&mut view);
let n2=Node::View{key:2,view:view(2)};
let n3=Node::View{key:3,view:view(3)};
let n1=Node::Row{gap:12.0,children:vec![n2,n3,]};
n1
}
