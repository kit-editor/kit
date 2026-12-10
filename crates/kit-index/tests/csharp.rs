use kit_index::{DeclKind, Index, Lang, Target, fuzzy_files};
use std::path::Path;

#[test]
fn csharp_files_symbols_and_navigation_in_a_mixed_workspace() {
    let root = std::env::temp_dir().join(format!("kit-csharp-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let script = "using Actor = World.Base;\nnamespace Game;\npublic class Player : Actor {\n    public void Play(Actor actor) { actor.Move(); }\n}";
    for (name, src) in [
        ("Player.CS", script),
        ("Base.cs", "namespace World { public class Base { public void Move() {} } }"),
        ("Model.cs", "namespace Other { class Base {} }\nnamespace World {\nstruct Pair { int x, y; }\nrecord Hero(int Id) : Base;\nenum State { Idle, Busy }\ninterface IActor { int Speed { get; } }\ndelegate void Notify();\n}"),
        ("Foreign.java", "package World; class Base { void Move() {} }"),
        ("Foreign.ts", "export class Base { Move() {} }"),
    ] {
        std::fs::write(root.join(name), src).unwrap();
    }

    let idx = Index::build(&root).unwrap();
    let file = idx.file_by_path(Path::new("Player.CS")).unwrap();
    assert_eq!(idx.files[file as usize].lang, Lang::CSharp);
    assert_eq!(fuzzy_files(&idx, "Player.CS", 1)[0].0, file);
    let base = idx.lookup("World.Base").into_iter().find(|&id| idx.files[idx.decl(id).file as usize].lang == Lang::CSharp).unwrap();
    let player = idx.lookup("Game.Player")[0];
    let hero = idx.lookup("World.Hero")[0];
    assert_eq!(idx.supers[player as usize], [base]);
    assert_eq!(idx.supers[hero as usize], [base]);
    for (name, kind) in [
        ("World.Pair", DeclKind::Struct), ("World.Pair.y", DeclKind::Property), ("World.Hero", DeclKind::Record),
        ("World.State.Idle", DeclKind::EnumEntry), ("World.IActor.Speed", DeclKind::Property), ("World.Notify", DeclKind::Delegate),
    ] {
        assert_eq!(idx.decl(idx.lookup(name)[0]).kind, kind);
    }
    let method = idx.members_of(base, "Move");
    assert_eq!(method.len(), 1);
    let col = script.lines().nth(3).unwrap().find("Move").unwrap() as u32;
    let (_, (targets, _)) = idx.goto_definition(file, 3, col).unwrap();
    assert_eq!(targets, [Target::Decl(method[0])]);
    let usages = idx.usages(method[0]);
    assert_eq!(usages.len(), 1);
    assert_eq!((usages[0].file, usages[0].line), (file, 3));
    std::fs::remove_dir_all(root).unwrap();
}
