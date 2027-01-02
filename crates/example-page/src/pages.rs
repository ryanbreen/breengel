//! What the program has to show: three pages, which link to one another.

/// A part of a page, from the top down.
#[derive(Clone, Copy)]
pub enum Part {
    Heading(&'static str),
    Text(&'static str),
    /// Its words, and the address that it leads to.
    Link(&'static str, &'static str),
    /// A picture with round corners and a shadow, and what it shows.
    Picture(&'static str),
    /// Three cards in a row: the words on each, and the colors that it goes from and to.
    Cards([(&'static str, [u32; 2]); 3]),
}

pub struct Page {
    pub address: &'static str,
    pub title: &'static str,
    pub parts: &'static [Part],
}

use Part::*;

pub const PAGES: [Page; 3] = [
    Page {
        address: "example:letters",
        title: "Letters",
        parts: &[
            Heading("Letters of the world"),
            Text("Each line below is the first article of the Universal Declaration of Human Rights, or its beginning. A font of the system \
                stands in where the page's own font does not have a letter."),
            Text("All human beings are born free and equal in dignity and rights."),
            Text("Все люди рождаются свободными и равными в своем достоинстве и правах."),
            Text("Όλοι οι άνθρωποι γεννιούνται ελεύθεροι και ίσοι στην αξιοπρέπεια και τα δικαιώματα."),
            Text("يولد جميع الناس أحرارًا متساوين في الكرامة والحقوق."),
            Text("כל בני האדם נולדו בני חורין ושווים בערכם ובזכויותיהם."),
            Text("सभी मनुष्यों को गौरव और अधिकारों के मामले में जन्मजात स्वतन्त्रता और समानता प्राप्त है।"),
            Text("มนุษย์ทั้งหลายเกิดมามีอิสระและเสมอภาคกันในเกียรติศักดิ์และสิทธิ"),
            Text("人人生而自由，在尊严和权利上一律平等。"),
            Text("すべての人間は、生まれながらにして自由であり、かつ、尊厳と権利とについて平等である。"),
            Text("모든 인간은 태어날 때부터 자유로우며 그 존엄과 권리에 있어 동등하다."),
            Text("And one line with both directions: the word שלום means peace, and so does سلام, in 2 of 3 words here. \u{1F54A}\u{FE0F} \u{1F308}"),
            Link("Go on to the colors", "example:colors"),
        ],
    },
    Page {
        address: "example:colors",
        title: "Colors",
        parts: &[
            Heading("Colors, shadows, and glass"),
            Text("The bar at the top of this window is glass: it blurs what goes under it. Scroll, and see."),
            Cards([("Dawn", [0xff9a5a, 0xff4e6a]), ("Sea", [0x2fd3c5, 0x2a6df5]), ("Dusk", [0x8a5cf6, 0x2b1e66])]),
            Heading("A picture"),
            Picture("A landscape of simple shapes"),
            Text("It has round corners, and a soft shadow lies under it."),
            Cards([("Leaf", [0xb6e35a, 0x2f9e44]), ("Stone", [0xaeb6c1, 0x4b5563]), ("Ember", [0xffd166, 0xd9480f])]),
            Link("Go on to the words about this program", "example:about"),
            Link("Back to the letters", "example:letters"),
        ],
    },
    Page {
        address: "example:about",
        title: "About",
        parts: &[
            Heading("About this program"),
            Text("It is an example of a program that shows pages of text. It has tabs, a history, a search, and sizes of text, and it is made \
                with the libraries of BreenGL alone."),
            Heading("The menus"),
            Text("Where the system has a menu bar, all that the program can do is there with its keys. Elsewhere the keys do the same."),
            Heading("For those who listen"),
            Text("The page is a tree of headings, texts, links, and pictures, and VoiceOver gets it as it is."),
            Link("An address of the web, which this program cannot reach", "https://example.com/"),
            Link("Back to the letters", "example:letters"),
        ],
    },
];
